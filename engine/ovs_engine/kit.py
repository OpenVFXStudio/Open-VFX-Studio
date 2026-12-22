"""The kit: what an agent-written pipeline gets (Open-VFX-Studio-dev plans/2026-12-10-model-engine-stage-3c-kit-techniques.md,
Decisions 1 and 2). A pipeline is Python code with one function, `def pipeline(kit, inputs)`, run by the engine's
`pipeline` op (engine.py) on the run's thread, with the models and add-ons it declared:

    kit.run(model, inputs, addons=None) -> Result   runs a declared family in this engine (its parts loaded and kept
                                                    by the memory manager, as for a normal run), or a declared one-shot
                                                    model through the core (the ask callback below). Families get a
                                                    seed only through the inputs the code passes. A picture (PIL), a
                                                    Path or a Result in the inputs is passed on as a file path.
    Result: kind, files (list of Path), image(i=0) (the i-th file as an RGB PIL image), data (the model's own
            answer), fps (a video answered as frames)

    kit.lora(id, strength=1.0)                                 entries for `addons=`, in the shape the core gives
    kit.controlnet(id, image, strength=1.0, start=0.0, end=1.0, mode=None)     inputs["addons"] (ovs_engine.addons);
    kit.ip_adapter(id, image, strength=0.6)                    a picture given is saved under out/_work/

    kit.parts(model) -> {part: object}     a declared family's loaded parts (through the memory manager, on the GPU as
    kit.pipe(model)                        the run's pick places them) and its pipeline (family.py's `build`)
    kit.decode(model, latents)             family.py's `decode(pipe, latents, report)`; an error for a family without

    kit.save_image(img, name=None) -> Path          what the pipeline makes: PNG (or .jpg/.webp when named so)
    kit.save_video(frames, fps, name=None) -> Path  MP4 through OVS's ffmpeg (OVS_FFMPEG), as generic.py encodes
    kit.save_audio(samples, rate, name=None) -> Path  16-bit WAV (stdlib wave); samples -1..1 floats or int16,
                                                      (n,) or (n, channels)
    A name is a file name only: path separators, drive letters and other characters a Windows file name cannot hold
    become "_", so whatever the name, the file lands in the run's `out` folder (a name taken already gets "-2", ...).

    kit.open_audio(path) -> (samples, rate)          any sound file (or a video's sound) through OVS's ffmpeg: float32
                                                      (n, channels), as save_audio takes them; also result.audio(i=0)
    kit.open(path), kit.fit, kit.canny, kit.softedge, kit.normal_from_depth   runners/controlmap.py's functions
    kit.report                                       progress(f), message(text), check() (raises once cancelled)
    kit.out                                          the run's output folder

The answer's `outputs` are everything `save_*` wrote, in order, or, when `pipeline` returns a list, only those saved
files (a returned file the kit did not save is an error). Saving nothing is an error. `steps` lists each model the
code used (kit.run, parts, pipe or decode), once, in the order of first use, with the variants of a family's parts.

A one-shot model (`{"oneShot": true}` in the request: detectors living in their own environments) is run by the core:
the engine parks its parts to RAM (the core's job needs the GPU), writes `{"id", "ask": n, "model", "inputs", "out"}`
and waits; the core answers `{"op": "answer", "id", "ask": n, "result": {"kind", "files"}}` (files relative to the
ask's `out`, or absolute) or `{..., "error": text}`, which raises RuntimeError(text) in the code. One declared
`keepLoaded` (its recipe says so) stays loaded in its own process for the pipeline's next calls of it; before a model of
this engine runs or is handed out, the kit asks the core to end it (`{"id", "ask": n, "release": true}`).

When the code changed global state the next runs would inherit (a patched torch function, a global torch flag:
ovs_engine/state.py), the answer's result carries `changed: true`; a pipeline that failed, was cancelled or called
exit() is answered with `changed: true` beside its error (engine.py). The core then starts a fresh engine when idle.

Errors name the line of the agent's code (`pipeline.py line N: ...`, its innermost line in the traceback); exit() and
KeyboardInterrupt in the code end the run with an error too, and the engine goes on. Cancel ends the run at the next
kit call, while waiting on an ask, and at the next turn of a loop in the pipeline's own code (a loop that calls nothing
of the kit still stops): sys.monitoring jump events on pipeline.py's code only, so no other code slows. The code's
print goes to the engine's log (stderr). Agent code is not sandboxed: it runs with the engine's rights.

`addons=` entries (and an `inputs["addons"]` the code writes) are built again from the declared records: only their
strength, start, end, image and mode count, checked as kit.lora / controlnet / ip_adapter check them; a run takes up to
5 LoRAs, one ControlNet and one IP-Adapter.
"""

from __future__ import annotations

import contextlib
import linecache
import os
import re
import shutil
import sys
import traceback
import types
import wave
from pathlib import Path
from typing import Any

from ovs_engine import state
from ovs_engine.families import Cancelled
from ovs_engine.runners import controlmap

FILE = "pipeline.py"  # the name the code is compiled under: its line numbers are the agent's
WORK = "_work"
ADDON_KINDS = {"lora": "a LoRA", "controlnet": "a ControlNet", "ipadapter": "an IP-Adapter"}
MAX_LORAS = 5  # as generate.rs MAX_LORAS
STRENGTH_TOP = {"lora": 2.0, "controlnet": 2.0, "ipadapter": 1.0}  # as generate.rs checks a run's add-ons
IMAGE_EXT = (".png", ".jpg", ".jpeg", ".webp")
_BAD = re.compile(r'[\x00-\x1f<>:"/\\|?*]')
_RESERVED = {
    "con", "prn", "aux", "nul", "conin$", "conout$", *(f"com{i}" for i in range(10)), *(f"lpt{i}" for i in range(10))
}


class PipelineError(RuntimeError):
    """A pipeline's failure, worded for the agent (the line of its code)."""


class Result:
    """What `kit.run` answers."""

    def __init__(self, kind: str, files: list[Path], data: dict | None = None, fps: float | None = None) -> None:
        self.kind = kind
        self.files = files
        self.data = data or {}
        self.fps = fps

    def image(self, i: int = 0) -> Any:
        try:
            path = self.files[i]
        except IndexError:
            raise RuntimeError(f"the result has {len(self.files)} file(s), no file {i}") from None
        return controlmap.open_picture(path)

    def audio(self, i: int = 0) -> Any:
        """The i-th file's sound: (samples, rate), as kit.open_audio gives them."""
        try:
            path = self.files[i]
        except IndexError:
            raise RuntimeError(f"the result has {len(self.files)} file(s), no file {i}") from None
        return _sound(path)

    def __repr__(self) -> str:
        return f"Result(kind={self.kind!r}, files={[str(f) for f in self.files]!r})"


class Kit:
    def __init__(self, engine: Any, report: Any, models: dict, addons: dict, out: str | Path) -> None:
        self._engine = engine
        self.report = report
        self._models = dict(models or {})
        self._addons = dict(addons or {})
        self.out = Path(out)
        self._work = self.out / WORK
        self._saved: list[dict] = []
        self._steps: dict[str, dict] = {}
        self._count = 0  # numbers work folders and pictures
        self._kept = False  # the core may hold a one-shot model loaded (`keepLoaded`): it goes before a family runs
        self._raw: set = set()  # memory keys of parts handed to the code itself (parts / pipe): dropped at the end

    # Running models

    def run(self, model: str, inputs: dict | None = None, addons: list | None = None) -> Result:
        self.report.check()
        declared = self._model(model)
        given = dict(inputs or {})
        # addons= (even an empty one) decides the run's add-ons; else inputs["addons"], when there, is built again too.
        # Either way nothing reaches the model that kit.lora / controlnet / ip_adapter did not build.
        if addons is not None or "addons" in given:
            entries = addons if addons is not None else given.get("addons")
            built = self._entries([] if entries is None and addons is None else entries)
            if built and declared.get("oneShot"):
                raise RuntimeError(f"add-ons go with a family model; {model} runs on its own (a one-shot model)")
            given["addons"] = built
        given = self._plain(given)
        if declared.get("oneShot"):
            where = self._folder("ask")
            keeps = bool(declared.get("keepLoaded"))
            self._kept = self._kept or keeps  # also when the ask fails: the core may have it loaded by then
            answer = self._engine.ask(self.report, model, given, where)
            self._kept = keeps  # any other model kept until now went first
            self._step(model, None)
            return _result(answer, where)
        self._make_room()
        where = self._folder("step")
        restart = getattr(self.report, "restart_progress", None)
        if callable(restart):
            restart()
        answer = self._engine._run_family(self.report, declared, given, where)
        if not isinstance(answer, dict):
            raise RuntimeError(f"{model} answered no result")
        self._step(model, answer.get("variants"))
        return _result(answer, where)

    # Add-ons

    def lora(self, id: str, strength: float = 1.0) -> dict:
        return self._addon(id, "lora", strength)

    def controlnet(
        self, id: str, image: Any, strength: float = 1.0, start: float = 0.0, end: float = 1.0, mode: str | None = None
    ) -> dict:
        entry = self._addon(id, "controlnet", strength, start, end)
        if mode is not None:
            modes = entry.get("modes") or []
            if modes and mode not in modes:
                raise RuntimeError(f"{_label(entry)} has the modes {', '.join(modes)}, not {mode!r}")
            entry["mode"] = mode
        entry["image"] = self._picture(image)
        return entry

    def ip_adapter(self, id: str, image: Any, strength: float = 0.6) -> dict:
        entry = self._addon(id, "ipadapter", strength)
        entry["image"] = self._picture(image)
        return entry

    # Low level

    def parts(self, model: str) -> dict:
        spec, keys, _pipe = self._ready(model)
        self._raw.update(keys.values())
        return {part: self._engine.mm.get(key) for part, key in keys.items()}

    def pipe(self, model: str) -> Any:
        spec, keys, pipe = self._ready(model)
        self._raw.update(keys.values())
        return pipe

    def decode(self, model: str, latents: Any) -> Any:
        spec, _keys, pipe = self._ready(model)
        decode = getattr(spec.module, "decode", None)
        if not callable(decode):
            raise RuntimeError(f"the {spec.id} family ({model}) has no decode")
        return decode(pipe, latents, self.report)

    # Saving

    def save_image(self, img: Any, name: str | None = None) -> Path:
        self.report.check()
        picture = _image(img)
        dest = self._dest(name, "image", IMAGE_EXT, ".png")
        if dest.suffix in (".jpg", ".jpeg") and picture.mode not in ("RGB", "L"):
            picture = picture.convert("RGB")
        picture.save(dest)
        return self._keep("image", dest)

    def save_video(self, frames: Any, fps: float, name: str | None = None) -> Path:
        self.report.check()
        if isinstance(fps, bool) or not isinstance(fps, (int, float)) or not 1 <= fps <= 240:
            raise RuntimeError(f"fps is a number from 1 to 240, not {fps!r}")
        pictures = [_image(f).convert("RGB") for f in frames]
        if not pictures:
            raise RuntimeError("a video needs at least one frame")
        size = pictures[0].size
        if any(p.size != size for p in pictures):
            raise RuntimeError(f"a video's frames are all one size; the first is {size[0]}×{size[1]}, another {next(p.size for p in pictures if p.size != size)}")
        even = (size[0] + size[0] % 2, size[1] + size[1] % 2)  # H.264 in yuv420p takes even sizes
        if even != size:
            from PIL import Image

            def padded(p: Any) -> Any:
                canvas = Image.new("RGB", even)
                canvas.paste(p, (0, 0))
                return canvas

            pictures = [padded(p) for p in pictures]
        from ovs_engine.generic import _encode

        dest = self._dest(name, "video", (".mp4",), ".mp4")
        _encode(pictures, int(fps) if float(fps).is_integer() else fps, self._folder("video"), dest)
        return self._keep("video", dest)

    def save_audio(self, samples: Any, rate: int, name: str | None = None) -> Path:
        self.report.check()
        if isinstance(rate, bool) or not isinstance(rate, int) or not 1000 <= rate <= 384000:
            raise RuntimeError(f"rate is samples per second (an integer such as 44100), not {rate!r}")
        data, channels = _pcm16(samples)
        dest = self._dest(name, "audio", (".wav",), ".wav")
        with wave.open(str(dest), "wb") as w:
            w.setnchannels(channels)
            w.setsampwidth(2)
            w.setframerate(rate)
            w.writeframes(data)
        return self._keep("audio", dest)

    # Helpers

    @staticmethod
    def open(path: Any) -> Any:
        if isinstance(path, Result):
            path = path.files[0]
        return controlmap.open_picture(path)

    @staticmethod
    def open_audio(path: Any) -> Any:
        return path.audio() if isinstance(path, Result) else _sound(path)

    fit = staticmethod(controlmap.fit)
    canny = staticmethod(controlmap.canny)
    softedge = staticmethod(controlmap.softedge)
    normal_from_depth = staticmethod(controlmap.normal_from_depth)

    # The answer

    def outputs(self, returned: Any) -> list[dict]:
        """What the pipeline made: every saved file, or those `pipeline` returned (a list of them)."""
        if returned is None:
            chosen = list(self._saved)
        elif isinstance(returned, (list, tuple)):
            by_path = {os.path.normcase(str(Path(s["file"]).resolve())): s for s in self._saved}
            chosen = []
            for item in returned:
                if isinstance(item, Result):
                    raise RuntimeError("pipeline() returned a model's result: save it with kit.save_image (or save_video, save_audio) and return what that gives")
                saved = by_path.get(os.path.normcase(str(Path(str(item)).resolve())))
                if saved is None:
                    raise RuntimeError(f"pipeline() returned {str(item)!r}, a file the kit did not save")
                if saved not in chosen:
                    chosen.append(saved)
        else:
            raise RuntimeError("pipeline() returns nothing (everything saved is kept) or a list of saved files")
        if not chosen:
            raise RuntimeError("the pipeline saved nothing: save what it makes with kit.save_image, kit.save_video or kit.save_audio")
        return chosen

    def steps(self) -> list[dict]:
        return list(self._steps.values())

    def raw_keys(self) -> set:
        """The memory keys of the parts the code got itself (kit.parts / kit.pipe): it may have changed them."""
        return set(self._raw)

    # Inside

    def _model(self, model: Any) -> dict:
        declared = self._models.get(model) if isinstance(model, str) else None
        if not isinstance(declared, dict):
            have = ", ".join(self._models) or "none"
            raise RuntimeError(f"the pipeline did not declare the model {model!r} (it declares: {have})")
        return declared

    def _family(self, model: str) -> dict:
        declared = self._model(model)
        if declared.get("oneShot"):
            raise RuntimeError(f"{model} runs on its own (a one-shot model): use kit.run")
        return declared

    def _ready(self, model: str) -> tuple:
        self.report.check()
        spec_req = self._family(model)
        self._make_room()
        spec, keys, pipe = self._engine._ready_family(self.report, spec_req, {})
        self._step(model, {part: key[2] for part, key in keys.items()})
        return spec, keys, pipe

    def _make_room(self) -> None:
        """Ends the one-shot model the core keeps loaded for this pipeline, when there may be one: a family needs the GPU."""
        if self._kept:
            self._engine.release(self.report)
            self._kept = False

    def _step(self, model: str, variants: dict | None) -> None:
        if model not in self._steps:
            self._steps[model] = {"model": model, **({"variants": dict(variants)} if variants is not None else {})}

    def _addon(self, id: Any, kind: str, strength: float, start: float = 0.0, end: float = 1.0) -> dict:
        record = self._addons.get(id) if isinstance(id, str) else None
        if not isinstance(record, dict):
            have = ", ".join(self._addons) or "none"
            raise RuntimeError(f"the pipeline did not declare the add-on {id!r} (it declares: {have})")
        if record.get("kind") != kind:
            raise RuntimeError(f"{_label(record)} is not {ADDON_KINDS[kind]} (it is {ADDON_KINDS.get(str(record.get('kind')), 'a kind OVS does not know')})")
        top = STRENGTH_TOP[kind]
        if not _number(strength) or not 0 <= strength <= top:
            raise RuntimeError(f"the strength of {_label(record)} is 0 to {top:g}, not {strength!r}")
        if not (_number(start) and _number(end) and 0 <= start < end <= 1):
            raise RuntimeError(f"start and end of {_label(record)} are 0 <= start < end <= 1, not {start!r} and {end!r}")
        return {**record, "id": id, "kind": kind, "strength": float(strength), "start": float(start), "end": float(end)}

    def _entries(self, entries: Any) -> list[dict]:
        if not isinstance(entries, (list, tuple)):
            raise RuntimeError("addons= is a list of what kit.lora, kit.controlnet and kit.ip_adapter return")
        built = [self._entry(a) for a in entries]
        kinds = [a["kind"] for a in built]
        if kinds.count("lora") > MAX_LORAS:
            raise RuntimeError(f"a run takes up to {MAX_LORAS} LoRAs")
        if kinds.count("controlnet") > 1 or kinds.count("ipadapter") > 1:
            raise RuntimeError("a run takes one ControlNet and one IP-Adapter at most")
        return built

    def _entry(self, entry: Any) -> dict:
        """An add-on entry built again from the declared record: of a given entry only the per-call fields count
        (strength, start, end, image, mode), through the same checks as kit.lora, kit.controlnet and kit.ip_adapter.
        Nothing else in it (a folder, a weight file) reaches the family."""
        if not isinstance(entry, dict) or not isinstance(entry.get("id"), str):
            raise RuntimeError("addons= takes what kit.lora, kit.controlnet and kit.ip_adapter return, for add-ons the pipeline declared")
        id = entry["id"]
        record = self._addons.get(id)
        kind = record.get("kind") if isinstance(record, dict) else None
        if kind == "lora":
            return self.lora(id, entry.get("strength", 1.0))
        if kind in ("controlnet", "ipadapter") and entry.get("image") is None:
            raise RuntimeError(f"{_label(record)} needs its picture: make the entry with kit.{'controlnet' if kind == 'controlnet' else 'ip_adapter'}(id, image)")
        if kind == "controlnet":
            return self.controlnet(
                id, entry["image"], entry.get("strength", 1.0), entry.get("start", 0.0), entry.get("end", 1.0), entry.get("mode")
            )
        if kind == "ipadapter":
            return self.ip_adapter(id, entry["image"], entry.get("strength", 0.6))
        return self._addon(id, "lora", 1.0)  # undeclared, or a kind OVS does not know: refused with its reason

    def _folder(self, what: str) -> Path:
        self._count += 1
        folder = self._work / f"{what}-{self._count}"
        folder.mkdir(parents=True, exist_ok=True)
        return folder

    def _picture(self, image: Any) -> str:
        """A picture for an add-on or a model's inputs as a file path: a PIL image is saved under out/_work/."""
        if isinstance(image, Result):
            if not image.files:
                raise RuntimeError("that result has no file")
            return str(image.files[0])
        if isinstance(image, (str, Path)):
            path = Path(image)
            if not path.is_file():
                raise RuntimeError(f"no picture at {str(image)!r}")
            return str(path)
        picture = _image(image)
        self._work.mkdir(parents=True, exist_ok=True)
        self._count += 1
        dest = self._work / f"picture-{self._count}.png"
        picture.save(dest)
        return str(dest)

    def _plain(self, value: Any) -> Any:
        """Inputs as JSON values: pictures, Paths and Results become file paths."""
        if isinstance(value, dict):
            return {str(k): self._plain(v) for k, v in value.items()}
        if isinstance(value, (list, tuple, set, frozenset)):
            return [self._plain(v) for v in value]
        if type(value).__module__ == "numpy" and hasattr(value, "tolist"):  # numpy scalars and arrays
            return self._plain(value.tolist())
        if isinstance(value, Result):
            return self._picture(value)
        if isinstance(value, Path):
            return str(value)
        if hasattr(value, "save") and hasattr(value, "mode") and hasattr(value, "size"):  # a PIL image
            return self._picture(value)
        return value

    def _dest(self, name: Any, kind: str, exts: tuple[str, ...], default_ext: str) -> Path:
        self.out.mkdir(parents=True, exist_ok=True)
        number = sum(1 for s in self._saved if s["kind"] == kind) + 1
        stem, ext = _safe_name(name, f"{kind}-{number}", exts, default_ext)
        taken = {os.path.normcase(Path(s["file"]).name) for s in self._saved}
        dest, n = self.out / f"{stem}{ext}", 1
        while os.path.normcase(dest.name) in taken or dest.exists():
            n += 1
            dest = self.out / f"{stem}-{n}{ext}"
        if dest.resolve().parent != self.out.resolve():  # never: the name has no separators left
            raise RuntimeError(f"cannot save {name!r} outside the run's folder")
        return dest

    def _keep(self, kind: str, dest: Path) -> Path:
        self._saved.append({"kind": kind, "file": str(dest)})
        return dest


def _result(answer: Any, where: Path) -> Result:
    data = answer if isinstance(answer, dict) else {}
    files: list[Path] = []
    for f in data.get("files") or []:
        p = Path(str(f))
        files.append(p if p.is_absolute() else where / p)
    fps = None
    if not files and isinstance(data.get("frames"), str):  # numbered frames (a video the core would encode)
        folder = (where / data["frames"]).parent
        files = sorted(folder.glob("*.png"))
        fps = data.get("fps")
    return Result(str(data.get("kind") or ""), files, data, fps)


def _label(record: dict) -> str:
    return str(record.get("name") or record.get("id"))


def _number(v: Any) -> bool:
    return isinstance(v, (int, float)) and not isinstance(v, bool) and v == v


def _safe_name(name: Any, default: str, exts: tuple[str, ...], default_ext: str) -> tuple[str, str]:
    """(stem, extension) of a file name that stays in its folder: separators, a drive's colon and other characters a
    Windows file name cannot hold become "_"; leading and trailing dots and spaces go; device names get a "_"."""
    raw = "" if name is None else str(name)
    s = _BAD.sub("_", raw).strip(" .")
    stem, ext = os.path.splitext(s)
    if ext.lower() in exts:
        ext = ext.lower()
    else:
        stem, ext = s, default_ext
    stem = stem.strip(" .")[:120] or default
    if stem.split(".")[0].strip(" ").lower() in _RESERVED:
        stem = "_" + stem
    return stem, ext


def _image(img: Any) -> Any:
    """A PIL image from a PIL image, a numpy array (H×W or H×W×3/4; floats are 0–1), a file path or a Result."""
    from PIL import Image

    if isinstance(img, Result):
        return img.image()
    if isinstance(img, (str, Path)):
        return controlmap.open_picture(img)
    if isinstance(img, Image.Image):
        return img
    import numpy as np

    if hasattr(img, "detach"):  # a torch tensor
        img = img.detach().cpu().numpy()
    a = np.asarray(img)
    if a.dtype.kind == "f":
        a = np.clip(a * 255.0 + 0.5, 0, 255)
    a = a.astype(np.uint8)
    if a.ndim == 3 and a.shape[2] == 1:
        a = a[..., 0]
    if a.ndim not in (2, 3) or (a.ndim == 3 and a.shape[2] not in (3, 4)):
        raise RuntimeError(f"a picture is H×W, H×W×3 or H×W×4, not the shape {a.shape}")
    return Image.fromarray(a)


def _sound(path: Any) -> Any:
    from ovs_engine.util import read_audio

    if not Path(path).is_file():
        raise RuntimeError(f"no sound file at {str(path)!r}")
    return read_audio(str(path))


def _pcm16(samples: Any) -> tuple[bytes, int]:
    import numpy as np

    if hasattr(samples, "detach"):
        samples = samples.detach().cpu().numpy()
    a = np.asarray(samples)
    if a.ndim == 1:
        a = a[:, None]
    if a.ndim != 2 or a.shape[0] == 0 or not 1 <= a.shape[1] <= 8:
        raise RuntimeError(f"audio samples are (n,) or (n, channels), not the shape {a.shape}")
    if a.dtype.kind == "f":
        a = np.round(np.clip(np.nan_to_num(a), -1.0, 1.0) * 32767.0)
    return a.astype("<i2").tobytes(), int(a.shape[1])


# Running a pipeline (the engine's `pipeline` op)


def run_pipeline(engine: Any, report: Any, req: dict) -> dict:
    """Compiles the request's code as pipeline.py, calls `pipeline(kit, inputs)` and answers its outputs and steps.
    Cancelled passes through; any other failure is a PipelineError naming the agent's line."""
    from ovs_engine.runners import engine_versions

    source = req.get("code")
    if not isinstance(source, str) or not source.strip():
        raise PipelineError("the pipeline has no code")
    out = Path(req["out"])
    out.mkdir(parents=True, exist_ok=True)
    kit = Kit(engine, report, req.get("models") or {}, req.get("addons") or {}, out)
    state.import_watched()  # so the baseline has them: the code's own import of one is no change
    before = state.fingerprint()  # global torch/diffusers state the code may change (the answer's `changed`)
    environ, path = dict(os.environ), list(sys.path)  # put back when the pipeline ends, however it ends
    module = types.ModuleType("ovs_pipeline")
    module.__file__ = FILE
    linecache.cache[FILE] = (len(source), None, source.splitlines(True), FILE)  # source lines in logged tracebacks
    sys.modules["ovs_pipeline"] = module  # dataclasses in the code look their module up here
    try:
        try:
            code = compile(source, FILE, "exec", dont_inherit=True)
        except SyntaxError as e:
            raise PipelineError(f"{FILE} line {e.lineno}: {e.msg}") from None
        except ValueError as e:  # a null byte
            raise PipelineError(f"{FILE}: {e}") from None
        if req.get("name"):
            report.message(f"Running the pipeline {req['name']}")
        # The code's print goes to the log (stderr), never into the protocol's lines on stdout (`say` writes to the
        # engine's own stdout object, which this leaves alone).
        with _StopOnCancel(code, report), contextlib.redirect_stdout(sys.stderr):
            try:
                exec(code, module.__dict__)
                fn = module.__dict__.get("pipeline")
                if not callable(fn):
                    raise PipelineError(f"{FILE} has no function pipeline(kit, inputs)")
                returned = fn(kit, dict(req.get("inputs") or {}))
                report.check()
                outputs = kit.outputs(returned)
            except (Cancelled, PipelineError):
                raise
            except BaseException as e:  # noqa: BLE001 - also exit() and KeyboardInterrupt: the engine goes on
                _log(engine, traceback.format_exc())  # here, while linecache still has the code's lines
                raise PipelineError(_worded(e)) from e
        answer = {"outputs": outputs, "steps": kit.steps(), "engine": engine_versions()}
        if state.changed(before):  # the core starts a fresh engine once it is idle (a failed run is changed anyway)
            answer["changed"] = True
        return answer
    finally:
        # Parts the code got raw may have been changed (a dtype round trip rounds weights, a patched module): they are
        # dropped, with every pipe that holds one, so the next run loads them clean. kit.run steps keep theirs.
        if kit.raw_keys():
            engine.forget(kit.raw_keys())
        os.environ.clear()
        os.environ.update(environ)
        sys.path[:] = path
        sys.modules.pop("ovs_pipeline", None)
        linecache.cache.pop(FILE, None)
        shutil.rmtree(out / WORK, ignore_errors=True)


def _log(engine: Any, text: str) -> None:
    log = getattr(engine, "log", None)
    if callable(log):
        log(text)


def _worded(e: BaseException) -> str:
    line = None
    tb = e.__traceback__
    while tb is not None:
        if tb.tb_frame.f_code.co_filename == FILE:
            line = tb.tb_lineno
        tb = tb.tb_next
    text = str(e) or e.__class__.__name__
    if isinstance(e, SystemExit):
        text = "the pipeline called exit()" + (f" ({e.code})" if e.code is not None else "") + ": return from pipeline() instead"
    elif not isinstance(e, RuntimeError) and str(e):
        text = f"{e.__class__.__name__}: {text}"
    return f"{FILE} line {line}: {text}" if line is not None else text


class _StopOnCancel:
    """Raises Cancelled at the next turn of a loop in the pipeline's own code once the run is cancelled, so a loop that
    calls nothing of the kit still stops (straight code ends by itself; endless recursion ends in RecursionError).
    sys.monitoring (Python 3.12+) jump events on pipeline.py's code objects only: no other code slows, and no
    callback runs per line. Without it (older Python, or no free tool id) the core's kill timeout is the stop."""

    TOOLS = (4, 3)  # ids no debugger, coverage or profiler claims

    def __init__(self, code: types.CodeType, report: Any) -> None:
        self._codes = list(_code_objects(code))
        self._report = report
        self._tool: int | None = None

    def __enter__(self) -> "_StopOnCancel":
        mon = getattr(sys, "monitoring", None)
        if mon is None:
            return self
        for tool in self.TOOLS:
            try:
                mon.use_tool_id(tool, "ovs pipeline stop")
            except ValueError:
                continue
            self._tool = tool
            break
        if self._tool is None:
            return self
        report = self._report

        def check(*_args: Any) -> None:
            if report.cancelled:
                raise Cancelled()

        try:
            mon.register_callback(self._tool, mon.events.JUMP, check)
            for c in self._codes:
                mon.set_local_events(self._tool, c, mon.events.JUMP)
        except Exception:  # noqa: BLE001 - no stop inside loops then (the core's kill timeout), never a lost id
            self.__exit__()
        return self

    def __exit__(self, *_exc: Any) -> None:
        if self._tool is None:
            return
        mon = sys.monitoring
        with contextlib.suppress(Exception):
            for c in self._codes:
                mon.set_local_events(self._tool, c, 0)
        with contextlib.suppress(Exception):
            mon.register_callback(self._tool, mon.events.JUMP, None)
        mon.free_tool_id(self._tool)
        self._tool = None


def _code_objects(code: types.CodeType):
    yield code
    for c in code.co_consts:
        if isinstance(c, types.CodeType):
            yield from _code_objects(c)
