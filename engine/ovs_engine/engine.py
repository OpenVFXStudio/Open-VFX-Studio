"""The long-lived engine (Open-VFX-Studio-dev specs/2026-12-09-model-engine-design.md): `python -m ovs_engine engine`.

One process per GPU, kept while OVS runs. Loaded model parts stay between runs; a memory manager (memory.py) moves
them between the GPU and RAM. JSON lines in on stdin, JSON lines out on stdout (one object per line):

    startup                                                  → {"ready": true}
    {"op": "run", "id", "family": dir, "familyId": the model's id,
     "pick": {part: {"variant", "place"}}, "files": {part: path, "shared": dir}, "inputs": {}, "out": dir}                               → {"id", "progress"}, {"id", "message"}, then
                                                               {"id", "result": {...}} or {"id", "error"}
    {"op": "pipeline", "id", "code", "name", "models": {id: {"family": dir, "familyId", "pick", "files"} | {"oneShot": true}},
     "addons": {id: record}, "inputs": {}, "out": dir}      → as a run, then {"id", "result": {"outputs": [{"kind",
                                                               "file"}], "steps": [{"model", "variants"?}], "engine"}}
                                                               or {"id", "error"}; a one-shot model asks the core:
                                                               {"id", "ask": n, "model", "inputs", "out"} (one with
                                                               "keepLoaded": true beside oneShot may stay loaded;
                                                               {"id", "ask": n, "release": true} ends it); the
                                                               result has "changed": true when the code changed
                                                               global state (ovs_engine/state.py), an error always
                                                               has it beside: {"id", "error", "changed": true}
    {"op": "warm", "id", "families": [{"family": dir, "familyId", "pick": {part: {"variant", "place": "ram"}}, "files"}]}
                                                             → {"id", "result": {"loaded": [{"family", "part",
                                                               "variant"}], "skipped": [{"family", "part", "why"}]}}
                                                               or {"id", "error": "cancelled"}
    {"op": "answer", "id", "ask": n, "result" | "error"}     the core's answer to an ask (nothing is written back;
                                                               "error": null counts as no error)
    {"op": "cancel", "id"}                                   the run ends with {"id", "error": "cancelled"}
    {"op": "status"}                                         → {"status": {"parts": [{"family", "part", "variant",
                                                               "place": "gpu|ram", "gb"}], "vramFreeGb", "ramGb"}}
    {"op": "park"}                                           → {"parked": true}
    {"op": "unload"}                                         → {"unloaded": true}
    {"op": "quit"}                                           ends the process (so does the end of stdin)

`place` in a run's pick: "gpu" parts are moved to the GPU before the run; "ramThenGpu" and "offload" parts stay in
RAM (the family brings them in when used: `report.use` moves a "ramThenGpu" part in whole, `report.offload` turns on
block offloading for an "offload" part, which then stays in RAM and streams to the GPU while it computes; an offloaded
part picked for "gpu" or "ramThenGpu" by a later run is loaded again). `files["shared"]` is the folder of the recipe's
shared files (configs, tokenizer, scheduler; a GGUF part's config is read from its `<part>/` subfolder there).
`ramGb` is the ceiling for parked parts; `vramFreeGb` is null until torch is loaded (or without CUDA). A run works on
its own thread, so cancel, status and park are answered while it works; one run at a time. Park and unload leave the
running run's parts alone.

A `warm` (a fresh engine the core started after agent code changed the old one's state) first imports the modules a
pipeline's fingerprint watches (ovs_engine/state.py), then loads the given parts into RAM through the memory manager, builds no pipeline and moves nothing to the GPU. It takes the run slot and checks for a
cancel between parts. A part it cannot load (its family or files gone, an unknown variant, no room left under the RAM
ceiling) is skipped with the reason and the warm goes on. A `run` or `pipeline` that comes while a warm works cancels
the warm and starts as soon as the part being loaded is in (the warm answers cancelled first); a cancel naming it
meanwhile cancels it. A failed run answers its error and the engine goes on. Anything else on stdout or stderr
is plain log output.

A pipeline (ovs_engine/kit.py) is agent-written code, `def pipeline(kit, inputs)`, run on the run's thread with the
models and add-ons it declares; it takes the run slot, cancel and kill of a run. Its families run here as runs do; a
one-shot model (a detector in its own environment) is run by the core: the engine parks its parts to RAM, writes the
ask and waits for the core's `answer` (a cancel ends the wait). Parts the code got raw (`kit.parts` / `kit.pipe`) may
have been changed, so they are dropped when the pipeline ends (`forget`) and the next run loads them clean.

`inputs["addons"]` (LoRAs, a ControlNet, an IP-Adapter: ovs_engine.addons) are passed on to the family, which applies
them around its pipeline call. A ControlNet's module is loaded here, kept in the memory manager under ("addon", id) like
a part (on the GPU beside the denoiser, block-offloaded beside an offloaded one), and given to the run as
`report.controlnets`; its status entry has family "addon", part = its id.

Torch may take no more GPU memory than is free plus what the engine holds, measured before each run
(`TorchMover._limit`), so a run that needs
more fails with an out-of-memory error instead of spilling into system RAM.

Env: OVS_ENGINE_VRAM_CAP_GB caps the GPU budget (for testing low-VRAM PCs; also applied to torch with
`set_per_process_memory_fraction`); OVS_ENGINE_RAM_GB is the ceiling for parked parts (default: half the system RAM).
"""

from __future__ import annotations

import gc
import json
import math
import os
import sys
import threading
import time
import traceback
from collections import OrderedDict
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, TextIO

from ovs_engine import addons, attention, families
from ovs_engine.families import Cancelled, FamilySpec
from ovs_engine.memory import MemoryManager
from ovs_engine.runners import engine_versions
from ovs_engine.util import device_of, error_words, private_stdin

GB = 1024**3  # GB as the rest of OVS shows memory (usage.rs)
# GPU memory left to other apps (the desktop, a browser) under the engine's limit: their use grows while it runs.
GPU_LIMIT_MARGIN_GB = 0.5
# The folder this engine runs from (the build's, or the one OVS_ENGINE names), said at start and in every run's log.
ENGINE_SOURCE = Path(__file__).resolve().parent.parent
QUIT_WAIT_S = 5.0
# Results kept by report.cached (encoded prompts), engine-wide.
CACHED = 8


class TorchMover:
    """Moves parts with torch. Imports torch on first use, so the engine starts without it."""

    def __init__(self, vram_cap_gb: float | None = None) -> None:
        self._cap = vram_cap_gb
        self._torch: Any = None
        self._dirty = False

    def _t(self) -> Any:
        if self._torch is None:
            import torch

            self._limit(torch)
            self._torch = torch
        return self._torch

    def _limit(self, torch: Any) -> None:
        """Caps what torch may take on the GPU: the cap when one is set, and never more than is free now plus what the engine
        already holds (less GPU_LIMIT_MARGIN_GB), measured at first use and again before each run ([`refresh`]): a game
        open when the engine started does not keep it small after it closes. Past the card, the NVIDIA driver on Windows spills into system RAM instead
        of failing, so a run that needs too much would fill the RAM and crawl, and the out-of-memory fallbacks (park
        the other parts, decode in tiles) would never run. With the limit it fails with torch's out-of-memory error."""
        if not torch.cuda.is_available():
            return
        free_b, total_b = torch.cuda.mem_get_info()
        total = total_b / GB
        limit = (free_b + torch.cuda.memory_reserved()) / GB - GPU_LIMIT_MARGIN_GB
        if self._cap:
            limit = min(limit, self._cap)
        torch.cuda.set_per_process_memory_fraction(max(0.01, min(1.0, limit / total)))

    def refresh(self) -> None:
        """The GPU limit measured again (before each run); nothing before torch is loaded."""
        if self._torch is not None:
            self._limit(self._torch)

    def to_gpu(self, obj: Any) -> Any:
        t = self._t()
        self.collect()
        if t.cuda.is_available():
            # What parked parts left in torch's cache is in segments cut to their tensors; a part moving in packs
            # into fresh ones (under a VRAM cap the cache counts against it, and fragments made an 8 GB card's
            # encoder fail by megabytes on the second run).
            t.cuda.empty_cache()
        return obj.to(device_of(t)) if hasattr(obj, "to") else obj

    def to_ram(self, obj: Any) -> Any:
        self._t()
        # What the part held on the GPU stays in torch's cache until emptied: the next collect() gives it back, so a
        # park really frees the GPU for other work (SAM, a render) and the free VRAM reads true.
        self._dirty = True
        # A part read memory-mapped points back at its file's pages: no fresh copy of it in RAM.
        families.restore_file_backed(obj)
        return obj.to("cpu") if hasattr(obj, "to") else obj

    def offload(self, obj: Any) -> Any:
        self._t()
        self.collect()
        return families.offload(obj)

    def drop(self, obj: Any) -> None:
        # The caller still holds `obj` here: its memory is freed at the next collect().
        self._dirty = True

    def collect(self) -> None:
        if self._dirty and self._torch is not None:
            self._dirty = False
            gc.collect()
            gpu = device_of(self._torch)
            if gpu != "cpu":
                getattr(self._torch, gpu).empty_cache()

    def free_vram_gb(self, wake: bool = True) -> float | None:
        """Free GPU memory now; None without CUDA, or when torch is not loaded yet and `wake` is false."""
        if self._torch is None and not wake:
            return None
        t = self._t()
        if not t.cuda.is_available():
            return None
        self.collect()
        free, _total = t.cuda.mem_get_info()
        return free / GB


class Report:
    """What a family's run calls: progress (0..1), messages, and check() between steps. Each raises Cancelled once
    the run is cancelled."""

    def __init__(self, engine: "Engine", run_id: Any, cancel: threading.Event, clock: Any = time.perf_counter) -> None:
        self._engine = engine
        self._id = run_id
        self._cancel = cancel
        self._last = -1.0
        # Where the run's time went (spec 2026-12-19-model-speed-design.md in ovs-dev): phase → seconds, the open
        # phase and when it began, and the end of each denoiser step.
        self._clock = clock
        self._began = clock()
        self._phases: dict[str, float] = {}
        self._open: tuple[str, float] | None = None
        self._steps: list[float] = []
        self.keys: dict[str, tuple] = {}  # the run's parts: part → memory key (set when the run starts)
        self.places: dict[str, str] = {}  # the run's parts: part → its place in the pick
        self.waiting: set = set()  # "gpu" parts held back for an encoder that computes first (their memory keys)
        self.controlnets: dict[str, Any] = {}  # the run's ControlNet modules: add-on id → module (addons.applied)

    @property
    def cancelled(self) -> bool:
        return self._cancel.is_set()

    def check(self) -> None:
        if self._cancel.is_set():
            raise Cancelled()

    def progress(self, fraction: float) -> None:
        self.check()
        f = max(0.0, min(1.0, float(fraction)))
        if f - self._last >= 0.01 or f >= 1.0:
            self._last = f
            self._engine.say(id=self._id, progress=round(f, 4))

    def message(self, text: str) -> None:
        self.check()
        self._engine.say(id=self._id, message=str(text))

    def phase(self, name: str) -> None:
        """Ends the open phase and starts `name` ("load", "prompt", "steps", "decode"): the run's timing adds each
        phase's seconds. The engine opens "load" itself."""
        now = self._clock()
        self._close(now)
        self._open = (str(name), now)
        if name == "steps":
            self._steps = [now]

    def step(self) -> None:
        """One denoiser step done (inside the "steps" phase)."""
        if not self._steps:
            self._steps = [self._clock() if self._open is None else self._open[1]]
        self._steps.append(self._clock())

    def timing(self) -> dict:
        """`{loadS, promptS, stepS, steps, decodeS, totalS}` in seconds; a phase never opened is left out. `stepS` is
        the median step after the first (the first carries warm-up), the first itself when it is the only one."""
        now = self._clock()
        phases = dict(self._phases)
        if self._open is not None:
            phases[self._open[0]] = phases.get(self._open[0], 0.0) + now - self._open[1]
        out: dict = {f"{name}S": round(s, 2) for name, s in phases.items() if name in ("load", "prompt", "decode")}
        gaps = [b - a for a, b in zip(self._steps, self._steps[1:])]
        if gaps:
            later = sorted(gaps[1:] or gaps)
            mid = len(later) // 2
            median = later[mid] if len(later) % 2 else (later[mid - 1] + later[mid]) / 2
            out["steps"] = len(gaps)
            out["stepS"] = round(median, 2)
        out["totalS"] = round(now - self._began, 2)
        return out

    def _close(self, now: float) -> None:
        if self._open is not None:
            name, since = self._open
            self._phases[name] = self._phases.get(name, 0.0) + now - since
            self._open = None

    def restart_progress(self) -> None:
        """Progress starts again from 0 (each model step of a pipeline reports its own 0..1)."""
        self._last = -1.0

    def place(self, part: str) -> str:
        """Where the run's pick places `part`: "gpu", "ramThenGpu" or "offload"."""
        if part not in self.keys:
            raise RuntimeError(f"the run has no part {part!r} (it has: {', '.join(self.keys) or 'none'})")
        return self.places.get(part, "gpu")

    def use(self, part: str) -> object:
        """This run's `part` on the GPU, whole (a "ramThenGpu" part, or a "gpu" part that using another part parked):
        other parts of the run may be parked to RAM to make room, none is dropped. Returns the loaded object."""
        self.check()
        return self._engine.use(self, part)

    def park(self, part: str) -> None:
        """This run's `part` back to RAM (a "ramThenGpu" part after its use)."""
        self.check()
        self._engine.park(self, part)

    def offload(self, part: str) -> object:
        """This run's `part` with block offloading on (a part placed "offload"): it stays in RAM and streams its
        blocks to the GPU while it computes. Slow; for a part too big for the GPU budget. Returns the loaded object."""
        self.check()
        return self._engine.offload(self, part)

    def on_gpu(self, part: str) -> bool:
        """Whether this run's `part` is on the GPU now. A part placed "gpu" waits in RAM until it is used when an encoder
        that waits in RAM computes first and cannot sit beside it."""
        return self._engine.on_gpu(self, part)

    def cached(self, kind: str, key: tuple, build: Any) -> Any:
        """`build()`'s result, kept by the engine for the next run that asks with the same family, parts, `kind` and
        `key` (an encoded prompt: a retake with a new seed skips the text encoder). At most [`CACHED`] results, the
        least recently used going first; a changed family.py starts afresh. Keep tensors on the CPU: they outlive the
        run."""
        return self._engine.cached(self, kind, key, build)

    def attention(self, part: str, tokens: int) -> str:
        """Sets the fastest attention kernel this PC has on this run's `part` (a diffusers model) for `tokens` tokens of
        its own heads, timed once per GPU and shape and remembered ([`attention.pick`]). "native" for a part without an
        attention shape or a kernel it cannot take. Returns the backend in use."""
        from ovs_engine import attention as attn

        obj = self._engine.part(self, part)
        config = getattr(obj, "config", None) or {}
        get = config.get if isinstance(config, dict) else (lambda k: getattr(config, k, None))
        heads, dim = get("num_attention_heads"), get("attention_head_dim")
        if not heads or not dim:
            return attn.NATIVE
        backend = attn.apply(obj, attn.pick(int(heads), int(dim), int(tokens), attention_cache()))
        self.message(f"Attention: {backend}")
        return backend

    def drop(self, part: str) -> None:
        """Frees this run's `part` from the GPU and from RAM (a part used once per run, such as a big text encoder after
        it has read the prompt), so the parts still to compute have the memory. The next run that needs it loads it
        again. The family must not use the dropped object afterwards in this run."""
        self.check()
        self._engine.drop(self, part)


@dataclass
class _Run:
    id: Any
    cancel: threading.Event
    report: Report | None = None
    thread: threading.Thread | None = None
    keys: set = field(default_factory=set)
    warm: bool = False  # a warm: a run or pipeline that comes meanwhile cancels it and goes next
    asks: int = 0  # a pipeline's asks so far (each is numbered)
    waiting: dict = field(default_factory=dict)  # ask number → _Ask, while the pipeline waits on it


@dataclass
class _Ask:
    done: threading.Event = field(default_factory=threading.Event)
    result: Any = None
    error: str | None = None


class Engine:
    def __init__(self, out: TextIO, err: TextIO, mover: Any, vram_cap_gb: float | None, ram_gb: float | None) -> None:
        self._out = out
        self._err = err
        self._write = threading.Lock()
        self._state = threading.Lock()  # guards _run and _pipes
        self.mover = mover
        self.cap = vram_cap_gb
        self.mm = MemoryManager(
            vram_gb=vram_cap_gb if vram_cap_gb is not None else math.inf,
            ram_gb=ram_gb if ram_gb is not None else math.inf,
            device=mover,
        )
        self._families: dict[str, FamilySpec] = {}
        # What families cached with report.cached (an encoded prompt): the most recently used last, at most CACHED.
        self._cached: OrderedDict = OrderedDict()
        self._cached_lock = threading.Lock()
        self._pipes: dict[tuple, tuple[Any, dict]] = {}  # (family, ((part, variant), ...)) → (pipe, {key: part})
        self._run: _Run | None = None
        self._next: _Run | None = None  # a run that came while a warm worked: it starts when the warm ends

    # Output

    def say(self, **kw: Any) -> None:
        line = json.dumps(kw, ensure_ascii=False) + "\n"
        with self._write:
            try:
                self._out.write(line)
                self._out.flush()
            except (OSError, ValueError):
                pass  # the core is gone; the read loop ends at the end of stdin

    def log(self, text: str) -> None:
        try:
            self._err.write(text)
            self._err.flush()
        except (OSError, ValueError):
            pass

    # Requests

    def handle(self, req: dict) -> bool:
        """Answers one request; False to quit."""
        op = req.get("op")
        if op in ("run", "pipeline", "warm"):
            self._start_run(req)
        elif op == "answer":
            self._answer(req)
        elif op == "cancel":
            with self._state:
                runs = (self._run, self._next)
            for run in runs:
                if run is not None and (req.get("id") is None or req.get("id") == run.id):
                    run.cancel.set()
        elif op == "status":
            self.say(status=self.status())
        elif op == "park":
            self.mm.park_all(protect=self._running_keys())
            self._after_moves()
            self.say(parked=True)
        elif op == "unload":
            with self._cached_lock:
                self._cached.clear()  # an encoded prompt can hold GPU memory; a running run builds its own again
            self.mm.drop_all(protect=self._running_keys())
            self._after_moves()
            self.say(unloaded=True)
        elif op == "quit":
            return False
        else:
            self.say(**_id_of(req), error=f"unknown op {op!r}")
        return True

    def status(self) -> dict:
        parts = [
            {"family": k[0], "part": k[1], "variant": k[2] if len(k) > 2 else "", "place": p["place"], "gb": p["gb"]}
            for p in self.mm.status()
            for k in [p["key"]]
        ]
        return {"parts": parts, "vramFreeGb": _round(self._free_vram(wake=False)), "ramGb": _round(self.mm.ram_gb)}

    def close(self) -> None:
        """Cancels a working run (waits a moment for it) and drops every part."""
        with self._state:
            run = self._run
            if self._next is not None:
                self._next.cancel.set()  # never started: dropped
                self._next = None
        if run is not None:
            run.cancel.set()
            if run.thread is not None:
                run.thread.join(QUIT_WAIT_S)
        self.mm.drop_all()
        with self._state:
            self._pipes.clear()
        self._collect()

    # Runs

    def _start_run(self, req: dict) -> None:
        run_id = req.get("id")
        if run_id is None:
            self.say(error="a run needs an id")
            return
        run = _Run(id=run_id, cancel=threading.Event(), warm=req.get("op") == "warm")
        run.report = Report(self, run_id, run.cancel)
        run.thread = threading.Thread(target=self._work, args=(run, req), name=f"run {run_id}", daemon=True)
        with self._state:
            working = self._run
            if working is not None:
                if working.warm and not run.warm and self._next is None:
                    working.cancel.set()  # the warm gives way: this run starts when it ends (_work)
                    self._next = run
                    return
                self.say(id=run_id, error=f"another run is working ({working.id}); one run at a time")
                return
            self._run = run
        run.thread.start()

    def _work(self, run: _Run, req: dict) -> None:
        answer: dict = {"error": "the run ended without an answer"}
        op = req.get("op")
        try:
            if run.cancel.is_set():  # cancelled while it waited on a warm
                raise Cancelled()
            if op == "pipeline":
                result = self._do_pipeline(run, req)
            elif op == "warm":
                result = self._do_warm(run, req)
            else:
                result = self._do_run(run, req)
            if run.cancel.is_set():
                raise Cancelled()
            answer = {"result": result}
        except Cancelled:
            answer = {"error": "cancelled"}
        except Exception as e:  # noqa: BLE001 - one failed run does not end the engine
            if not _pipeline_error(e):  # kit.run_pipeline logged the code's own traceback already
                self.log(traceback.format_exc())
            answer = {"error": error_words(e)}
        except BaseException as e:  # noqa: BLE001 - SystemExit or the like from a family: answered, the engine goes on
            self.log(traceback.format_exc())
            answer = {"error": error_words(e) if str(e) else e.__class__.__name__}
        finally:
            if op == "pipeline" and "error" in answer:
                answer["changed"] = True  # agent code that did not end well may have left anything behind
            with self._state:
                # Before the last line: the core may send the next run as soon as it reads it. A run that waited on
                # this warm takes the slot.
                following, self._next = self._next, None
                self._run = following
            self.say(id=run.id, **answer)
            if following is not None and following.thread is not None:
                following.thread.start()

    def _do_run(self, run: _Run, req: dict) -> Any:
        report = run.report
        assert report is not None
        return self._run_family(report, req, req.get("inputs") or {}, req["out"])

    def _do_pipeline(self, run: _Run, req: dict) -> Any:
        from ovs_engine import kit

        assert run.report is not None
        return kit.run_pipeline(self, run.report, req)

    def _do_warm(self, run: _Run, req: dict) -> dict:
        """Loads each entry's picked parts into RAM (no pipeline, nothing to the GPU); a part that cannot be loaded is
        skipped with the reason. Cancelled between parts."""
        report = run.report
        assert report is not None
        entries = req.get("families")
        if not isinstance(entries, list):
            raise RuntimeError("a warm needs a list of families")
        from ovs_engine import state

        state.import_watched()  # the next pipeline's baseline has them, even when nothing loads here
        loaded: list[dict] = []
        skipped: list[dict] = []

        def skip(folder: str, part: str, e: BaseException | str) -> None:
            why = e if isinstance(e, str) else error_words(e)
            self.log(f"warm: skipped {part or 'every part'} of {folder or '(no family)'}: {why}\n")
            skipped.append({"family": folder, "part": part, "why": why})

        for entry in entries:
            report.check()
            entry = entry if isinstance(entry, dict) else {}
            folder = str(entry.get("family") or "")
            pick = entry.get("pick")
            files = entry.get("files") if isinstance(entry.get("files"), dict) else {}
            if not folder or not isinstance(pick, dict):
                skip(folder, "", "a warm entry names a family folder and its pick")
                continue
            try:
                spec = self._family(entry)
            except Exception as e:  # noqa: BLE001 - its files are gone (removed meanwhile): the others still load
                for part in pick:
                    skip(folder, str(part), e)
                continue
            for part, chosen in pick.items():
                report.check()
                variant_id = str(chosen.get("variant") or "") if isinstance(chosen, dict) else ""
                key = (spec.id, part, variant_id)
                try:
                    if not self.mm.has(key):
                        variant = spec.variant(part, variant_id)
                        gb = families.size_gb((spec.data.get("parts") or {}).get(part) or {}, variant)
                        held = sum(p["gb"] for p in self.mm.status() if p["place"] == "ram")
                        if held + gb > self.mm.ram_gb:
                            raise RuntimeError(f"no room for {gb:.1f} GB more under the RAM ceiling")
                        obj = families.load_part(spec, part, variant, files.get(part), self.mover, shared=files.get("shared"))
                        self.mm.add(key, obj, gb, "ram")
                except Exception as e:  # noqa: BLE001 - one part that does not load does not end the warm
                    skip(folder, part, e)
                    continue
                loaded.append({"family": folder, "part": part, "variant": variant_id})
        report.check()
        return {"loaded": loaded, "skipped": skipped}

    def _run_family(self, report: Report, spec_req: dict, inputs: dict, out: str | Path) -> Any:
        """One run of a family (`spec_req`: its "family" folder, "familyId", "pick" and "files") with `inputs`, writing into `out`:
        a `run` op, or one step of a pipeline."""
        report.phase("load")
        spec, keys, pipe = self._ready_family(report, spec_req, inputs)
        report.phase("run")  # the family's own phases follow; time outside them is not reported on its own
        out = Path(out)
        out.mkdir(parents=True, exist_ok=True)
        report.check()
        with attention.for_the_gpu():
            result = spec.module.run(pipe, inputs, out, report)
        if isinstance(result, dict):  # what this run used, for the asset's recipe card, and where its time went
            timing = report.timing()
            report.message("timing: " + _timing_line(timing))
            result = {
                **result,
                "variants": {part: key[2] for part, key in keys.items()},
                "engine": engine_versions(),
                "timing": timing,
            }
        return result

    def _ready_family(self, report: Report, spec_req: dict, inputs: dict) -> tuple[FamilySpec, dict, Any]:
        """The family's picked parts loaded and placed (with the ControlNets of `inputs["addons"]`) and its pipeline:
        (spec, {part: memory key}, pipe). The parts become the running run's (park and unload leave them alone)."""
        spec = self._family(spec_req)
        pick: dict = spec_req.get("pick") or {}
        if not pick:
            raise RuntimeError("the run picks no parts")
        files: dict = spec_req.get("files") or {}
        for part, chosen in pick.items():
            if not isinstance(chosen, dict) or not chosen.get("variant"):
                raise RuntimeError(f"the run's pick for {part!r} names no variant")
        keys = {part: (spec.id, part, str(chosen["variant"])) for part, chosen in pick.items()}
        places = {part: str(chosen.get("place") or "gpu") for part, chosen in pick.items()}
        variants = {part: spec.variant(part, keys[part][2]) for part in pick}
        infos = {part: (spec.data.get("parts") or {}).get(part) or {} for part in pick}
        run = self._current()
        with self._state:
            run.keys = set(keys.values())
        report.keys = dict(keys)
        report.places = dict(places)
        report.family_dir = spec.dir
        # The run's add-ons are part of what a cached result depends on (a LoRA can change the text encoder).
        report.addon_key = json.dumps(
            sorted(json.dumps(a, sort_keys=True, default=str) for a in inputs.get("addons") or [])
        )
        report.message(f"Engine source: {ENGINE_SOURCE}")  # which engine ran: the build's, or OVS_ENGINE's
        report.message(
            "Parts: "
            + ", ".join(
                f"{part} {keys[part][2]} ({families.dtype_for(infos[part], variants[part])}, {places[part]})"
                for part in pick
            )
        )

        # Another model than the last: every part of the previous ones goes first, dropped. A model's declared sizes miss
        # what it really holds (LTX-2.5 held 41 GB), so room by sizes alone let FLUX load on top of it to 92% commit.
        previous = [
            p["key"]
            for p in self.mm.status()
            if isinstance(p["key"], tuple) and p["key"][0] not in (spec.id, "addon")
        ]
        if previous:
            for key in previous:
                self.mm.drop(key)
            self._after_moves()
            names = sorted({str(k[0]) for k in previous})
            report.message(f"Freed the previous model ({', '.join(names)}): {len(previous)} parts")
        # Room first: other models' parts go (dropped, never parked into RAM) before this run loads its own on top of them.
        sizes = {part: families.size_gb(infos[part], variants[part]) for part in pick}
        missing = [p for p in pick if not self.mm.has(keys[p])]
        if missing:
            gpu_need = max(
                sum(sizes[p] for p in pick if places[p] == "gpu"),
                max((sizes[p] for p in pick if places[p] == "ramThenGpu"), default=0.0),
            )
            self.mm.vram_gb = self._budget()
            self.mm.room(sum(sizes[p] for p in missing), gpu_need, protect=keys.values())
            self._after_moves()
        for part in pick:
            report.check()
            if self.mm.offloaded(keys[part]) and places[part] != "offload":
                self.mm.drop(keys[part])  # block offloading cannot be undone in place: load it again
                self._after_moves()
            if self.mm.has(keys[part]):
                continue
            report.message(f"Loading {part} ({keys[part][2]})")
            shared = files.get("shared")
            obj = families.load_part(spec, part, variants[part], files.get(part), self.mover, shared=shared)
            backed = families.file_backed(obj, variants[part])  # parked later, it points back at its file: no copy
            self.mm.add(
                keys[part],
                obj,
                families.size_gb(infos[part], variants[part]),
                "ram",
                file_backed=backed,
                private_gb=float(getattr(obj, "_ovs_private_gb", 0.0)) if backed else 0.0,
            )

        denoiser_offloaded = any(places[p] == "offload" and infos[p].get("role") == "denoiser" for p in pick)
        controlnets = [a for a in inputs.get("addons") or [] if a.get("kind") == "controlnet"]
        net_keys = self._load_controlnets(run, report, controlnets, denoiser_offloaded)

        report.check()
        refresh = getattr(self.mover, "refresh", None)  # the GPU limit measured again: other apps come and go
        if callable(refresh):
            refresh()
        self.mm.vram_gb = self._budget()
        on_gpu = [keys[p] for p in pick if places[p] == "gpu"]
        keep = [*keys.values(), *net_keys]
        # An encoder that waits in RAM computes first. When the GPU cannot hold it beside the "gpu" parts, moving those
        # in now would only park them again when it is used (a full copy of each in RAM): they wait for their turn and
        # the family's `use` brings each in right before it computes.
        waiting = [infos[p] for p in pick if places[p] == "ramThenGpu"]
        if waiting:
            gpu_gb = sum(families.size_gb(infos[p], variants[p]) for p in pick if places[p] == "gpu")
            biggest = max(families.size_gb(infos[p], variants[p]) for p in pick if places[p] == "ramThenGpu")
            if gpu_gb + biggest > self.mm.vram_gb:
                report.waiting = set(on_gpu)
                on_gpu = []
        if net_keys and denoiser_offloaded:
            for key in net_keys:  # beside a block-offloaded denoiser a ControlNet streams the same way
                self.mm.offload(key, keep=keep)
        else:
            on_gpu += net_keys  # with the denoiser
        self.mm.need(on_gpu, keep=keep)
        self._after_moves()
        return spec, keys, self._pipe(spec, keys, files)

    def _current(self) -> _Run:
        with self._state:
            run = self._run
        if run is None:
            raise RuntimeError("no run is working")
        return run

    # A pipeline's asks (one-shot models the core runs)

    def ask(self, report: Report, model: str, inputs: dict, out: Path) -> Any:
        """Asks the core to run the one-shot `model` with `inputs` into `out`, and waits for its answer (the result).
        Every part is parked to RAM first: the core's job needs the GPU. An error answer raises RuntimeError; a cancel
        ends the wait with Cancelled."""
        report.check()
        self.mm.park_all()
        self._after_moves()
        return self._ask(report, model=model, inputs=inputs, out=str(out))

    def release(self, report: Report) -> None:
        """Asks the core to end the one-shot model it keeps loaded for this pipeline (a recipe's `keepLoaded`), and
        waits until it is gone: a model of this engine needs the GPU."""
        report.check()
        self._ask(report, release=True)

    def _ask(self, report: Report, **what: Any) -> Any:
        run = self._current()
        waiting = _Ask()
        with self._state:
            run.asks += 1
            n = run.asks
            run.waiting[n] = waiting
        try:
            self.say(id=run.id, ask=n, **what)
            while not waiting.done.wait(0.05):
                report.check()
        finally:
            with self._state:
                run.waiting.pop(n, None)
        report.check()
        if waiting.error is not None:
            raise RuntimeError(waiting.error)
        return waiting.result

    def _answer(self, req: dict) -> None:
        ask = req.get("ask")
        waiting = None
        if isinstance(ask, int) and not isinstance(ask, bool):
            with self._state:
                run = self._run
                waiting = run.waiting.get(ask) if run is not None and req.get("id") == run.id else None
        if waiting is None:  # never a line on stdout: the core reads {id, error} as the end of a run
            self.log(f"an answer no ask waits for (id {req.get('id')!r}, ask {ask!r})\n")
            return
        if req.get("error") is not None:
            waiting.error = str(req.get("error") or "the model failed")
        else:
            waiting.result = req.get("result")
        waiting.done.set()

    def _load_controlnets(self, run: _Run, report: Report, entries: list[dict], offloaded: bool) -> list[tuple]:
        """The run's ControlNet modules, loaded on the CPU and kept in the memory manager under ("addon", id) like a
        part (so a later run with the same ControlNet loads nothing). They go to `report.controlnets`. One kept
        block-offloaded is loaded again when this run's denoiser is not offloaded (as a part is)."""
        report.controlnets = {}
        net_keys: list[tuple] = []
        for entry in entries:
            report.check()
            key = ("addon", str(entry["id"]))
            if self.mm.offloaded(key) and not offloaded:
                self.mm.drop(key)
                self._after_moves()
            if not self.mm.has(key):
                report.message(f"Loading ControlNet {entry.get('name') or entry['id']}")
                module = addons.load_controlnet(entry)
                self.mm.add(key, module, addons.size_gb(entry["dir"]), "ram")
            with self._state:
                run.keys.add(key)
            net_keys.append(key)
            report.controlnets[key[1]] = self.mm.get(key)
        return net_keys

    def _family(self, req: dict) -> FamilySpec:
        """The family of a request (its "family" folder and "familyId"). After an update its folder holds other code: that
        is read, and the parts the old code loaded go."""
        where, model = str(Path(str(req["family"])).resolve()), str(req.get("familyId") or "")
        spec = self._families.get(where)
        if spec is None or spec.model != model or spec.code != families.code_of(where):
            old, spec = spec, families.load_family(where, model)
            if old is not None:
                self.forget({p["key"] for p in self.mm.status() if isinstance(p["key"], tuple) and p["key"][0] == old.id})
            self._families[where] = spec
        return spec

    def _pipe(self, spec: FamilySpec, keys: dict, files: dict) -> Any:
        """The family's pipeline for these loaded parts: built once per set of loaded parts (and shared files)."""
        parts = {part: self.mm.get(key) for part, key in keys.items()}
        sig = (spec.id, tuple(sorted((part, key[2]) for part, key in keys.items())), files.get("shared"))
        with self._state:
            cached = self._pipes.get(sig)
        if cached is not None and all(cached[1].get(keys[p]) is obj for p, obj in parts.items()):
            return cached[0]
        pipe = spec.module.build(parts, dict(files))
        with self._state:
            self._pipes[sig] = (pipe, {keys[p]: obj for p, obj in parts.items()})
        return pipe

    def _after_moves(self) -> None:
        """Forgets pipelines that hold a dropped part (so its memory can go), then lets the mover free memory."""
        with self._state:
            stale = [
                sig
                for sig, (_pipe, held) in self._pipes.items()
                if any(self.mm.get(key) is not obj for key, obj in held.items())
            ]
            for sig in stale:
                del self._pipes[sig]
        self._collect()

    def forget(self, keys: set) -> None:
        """Drops these parts (and every pipe that holds one): the next run that needs them loads them again."""
        for key in keys:
            self.mm.drop(key)
        self._after_moves()

    def _running_keys(self) -> set:
        with self._state:
            return set(self._run.keys) if self._run is not None else set()

    def use(self, report: Report, part: str) -> Any:
        key = self._key(report, part)
        report.waiting.discard(key)
        self.mm.vram_gb = self._budget()
        self.mm.need([key], keep=report.keys.values())
        self._after_moves()
        return self.mm.get(key)

    def on_gpu(self, report: Report, part: str) -> bool:
        return self.mm.on_gpu(self._key(report, part))

    def cached(self, report: Report, kind: str, key: tuple, build: Any) -> Any:
        where = getattr(report, "family_dir", None)
        try:
            changed = (Path(where) / "family.py").stat().st_mtime_ns if where else 0
        except OSError:
            changed = 0
        addons = getattr(report, "addon_key", "")
        full = (str(where), changed, tuple(sorted(report.keys.items())), addons, str(kind), tuple(key))
        with self._cached_lock:
            if full in self._cached:
                self._cached.move_to_end(full)
                return self._cached[full]
        value = build()
        with self._cached_lock:
            self._cached[full] = value
            while len(self._cached) > CACHED:
                self._cached.popitem(last=False)
        return value

    def part(self, report: Report, part: str) -> Any:
        """This run's loaded `part`, wherever it is."""
        return self.mm.get(self._key(report, part))

    def park(self, report: Report, part: str) -> None:
        key = self._key(report, part)
        if not self.mm.has(key):
            return  # dropped earlier in this run: nothing to park
        self.mm.park([key], keep=report.keys.values())
        self._after_moves()
        if report.places.get(part) == "ramThenGpu":  # the encoder done; a park of anything else frees nothing for them
            self._bring_waiting(report)

    def drop(self, report: Report, part: str) -> None:
        # No waiting parts come in here: a family that drops follows the newer rules and `use`s each part itself (MiniMax
        # H3 drops its encoder before the keyframes' VAE encode, which would only park the transformer again).
        self.forget({self._key(report, part)})

    def _bring_waiting(self, report: Report) -> None:
        """The "gpu" parts held back for the encoder, onto the GPU once the encoder (a "ramThenGpu" part) is parked: a family written before
        the rules said to `use` every part computes with them where it expects them."""
        waiting = [k for k in report.waiting if self.mm.has(k)]
        report.waiting = set()
        if waiting:
            self.mm.vram_gb = self._budget()
            self.mm.need(waiting, keep=report.keys.values())
            self._after_moves()

    def offload(self, report: Report, part: str) -> Any:
        key = self._key(report, part)
        self.mm.offload(key, keep=report.keys.values())
        self._after_moves()
        return self.mm.get(key)

    @staticmethod
    def _key(report: Report, part: str) -> tuple:
        key = report.keys.get(part)
        if key is None:
            raise RuntimeError(f"the run has no part {part!r} (it has: {', '.join(report.keys) or 'none'})")
        return key

    # Memory

    def _budget(self) -> float:
        """The GPU budget for parts: what is free now plus what our parts hold, under the cap."""
        free = self._free_vram(wake=True)
        budget = free + self.mm.gpu_gb() if free is not None else math.inf
        return min(self.cap, budget) if self.cap is not None else budget

    def _free_vram(self, wake: bool) -> float | None:
        probe = getattr(self.mover, "free_vram_gb", None)
        return probe(wake=wake) if callable(probe) else None

    def _collect(self) -> None:
        collect = getattr(self.mover, "collect", None)
        if callable(collect):
            collect()


def attention_cache() -> Path:
    """Where the attention picks are remembered: `<engine>/cache/attention.json` (the engine's environment is
    `<engine>/env`, this Python's prefix)."""
    return Path(sys.prefix).parent / "cache" / "attention.json"


def _timing_line(t: dict) -> str:
    """`load 12.3 s, prompt 8.1 s, 30 steps at 33.0 s, decode 41.2 s, total 1052.0 s` (what the run has)."""
    parts = [f"{name} {t[f'{name}S']} s" for name in ("load", "prompt") if f"{name}S" in t]
    if "steps" in t:
        parts.append(f"{t['steps']} steps at {t['stepS']} s")
    if "decodeS" in t:
        parts.append(f"decode {t['decodeS']} s")
    parts.append(f"total {t['totalS']} s")
    return ", ".join(parts)


def _pipeline_error(e: BaseException) -> bool:
    from ovs_engine.kit import PipelineError

    return isinstance(e, PipelineError)


def _id_of(req: dict) -> dict:
    return {"id": req["id"]} if "id" in req else {}


def _round(gb: float | None) -> float | None:
    if gb is None or math.isinf(gb):
        return None
    return round(gb, 2)


def _env_gb(env: Any, name: str, err: TextIO) -> float | None:
    raw = (env.get(name) or "").strip()
    if not raw:
        return None
    try:
        gb = float(raw)
    except ValueError:
        err.write(f"ignoring {name}={raw!r}: not a number\n")
        return None
    return gb if gb > 0 else None


def _half_system_ram() -> float | None:
    """Half the system RAM, from psutil when it is installed, else os.sysconf (not on Windows); None if unknown."""
    total = None
    try:
        import psutil  # type: ignore[import-not-found]

        total = psutil.virtual_memory().total
    except Exception:  # noqa: BLE001 - not installed, or no answer on this OS
        try:
            total = os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES")
        except (AttributeError, ValueError, OSError):
            total = None
    return total / GB / 2 if total else None


def main(
    stdin: TextIO | None = None,
    stdout: TextIO | None = None,
    *,
    stderr: TextIO | None = None,
    mover: Any = None,
    env: Any = None,
) -> int:
    stdin = stdin or (private_stdin() if sys.platform == "win32" else sys.stdin)
    stdout = stdout or sys.stdout
    stderr = stderr or sys.stderr
    env = os.environ if env is None else env
    # Which engine runs (the build's, or the one OVS_ENGINE names): a check on the wrong one looks like a failed fix.
    stderr.write(f"engine source: {ENGINE_SOURCE}\n")
    stderr.flush()
    cap = _env_gb(env, "OVS_ENGINE_VRAM_CAP_GB", stderr)
    ram = _env_gb(env, "OVS_ENGINE_RAM_GB", stderr)
    if ram is None:
        ram = _half_system_ram()
    engine = Engine(stdout, stderr, mover if mover is not None else TorchMover(cap), cap, ram)
    engine.say(ready=True)
    try:
        while True:
            line = stdin.readline()
            if not line:
                break
            line = line.strip()
            if not line:
                continue
            try:
                req = json.loads(line)
                if not isinstance(req, dict):
                    raise ValueError("expected a JSON object")
            except ValueError as e:
                engine.say(error=f"bad request line: {e}")
                continue
            try:
                if not engine.handle(req):
                    break
            except Exception as e:  # noqa: BLE001 - one bad request does not end the engine
                engine.log(traceback.format_exc())
                engine.say(**_id_of(req), error=error_words(e))
    finally:
        engine.close()
    return 0
