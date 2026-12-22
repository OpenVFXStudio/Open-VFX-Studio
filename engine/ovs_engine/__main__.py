"""The OVS generator engine (Open-VFX-Studio-dev specs/2026-12-07-generator-design.md).

`engine` is the long-lived engine for model families (engine.py has its protocol), `keep` one adapter kept loaded for a
pipeline; the other commands below run one process per job. The core starts `python -m ovs_engine <command>` and writes
the job as JSON on stdin; the engine answers with JSON lines on stdout:

    {"progress": 0.4}            how far it is (0..1)
    {"message": "Loading…"}       a line for the job log
    {"result": {...}}             the outcome (last line)
    {"error": "…"}                what went wrong (then a non-zero exit); fetch adds {"gated": {"repo", "status"}} when
                                  Hugging Face refused a repository (401 or 403)

Anything else on stdout or stderr is plain log output.

Commands:
    fetch     {"files": [{"repo", "allow"?, "revision"?}]}   download model files into HF_HOME
    generate  {"recipe": dir, "model": id, "inputs": {...}, "out": dir, "runner"?, "repo"?, "revision"?, "remoteCode"?,
               "offline"?, "modelFiles"?: {repo: revision}}
              run the recipe's adapter, or its runner (ovs_engine/runners) for the repository. An agent-made model
              runs offline (Hugging Face) with only the files the user allowed; util.model_dir(repo) finds them. A
              runner gets `modelFiles` as its model's `files` (the pose recipe's second repository, its detector).
    keep      the same jobs for one adapter whose recipe says `keepLoaded`, one JSON line each with its number as
              "call"; its {"result"} or {"error"} carries that number. The adapter is loaded once and its generate called
              per job; an error ends the process, as the end of stdin does (the next call gets a fresh one)
    imports   {"code", "envs"?, "ask"?}   what a pipeline's code imports that is not here (imports.py), before its job
    smoke     {"runner", "repo", "revision", "remoteCode", "out"}   try a runner's model once on a tiny input
    serve     a picking session: JSON lines in, JSON lines out, the model kept loaded between clicks
              {"op": "load", "repo", "revision"?, "remoteCode"?}          → {"ready": true}
              {"op": "pick", "image", "out", "box"?, "points"?: [{x, y, keep}]}  → {"mask": out}  (pixels of the image)
              {"op": "quit"}
    engine    the long-lived engine (Open-VFX-Studio-dev specs/2026-12-09-model-engine-design.md): families' parts stay
              loaded between runs and a memory manager moves them between GPU and RAM; JSON lines both ways
              (run, cancel, status, park, unload, quit), see ovs_engine/engine.py
"""

from __future__ import annotations

import importlib.util
import json
import os
import sys
import threading
import time
import traceback
from pathlib import Path


def say(**kw) -> None:
    sys.stdout.write(json.dumps(kw, ensure_ascii=False) + "\n")
    sys.stdout.flush()


class Report:
    """What an adapter calls to report: progress (0..1 of its own work) and log messages."""

    def __init__(self) -> None:
        self._last = -1.0

    def progress(self, fraction: float) -> None:
        f = max(0.0, min(1.0, float(fraction)))
        if f - self._last >= 0.01 or f >= 1.0:
            self._last = f
            say(progress=round(f, 4))

    def message(self, text: str) -> None:
        say(message=str(text))


def _dir_size(p: Path) -> int:
    total = 0
    for root, _dirs, files in os.walk(p):
        for f in files:
            try:
                total += os.path.getsize(os.path.join(root, f))
            except OSError:
                pass
    return total


class HubRefused(Exception):
    """Hugging Face refused a repository (401: no or a wrong account, 403: the terms are not accepted)."""

    def __init__(self, repo: str, status: int) -> None:
        super().__init__(f"Hugging Face refused {repo} ({status})")
        self.repo = repo
        self.status = status


def _refusal_status(e: BaseException) -> int | None:
    """401 or 403 when `e` (or what it wraps) is Hugging Face refusing the request; a gated-repository error with no
    status counts as 403 (the terms are not accepted)."""
    seen: set[int] = set()
    cur: BaseException | None = e
    while cur is not None and id(cur) not in seen:
        seen.add(id(cur))
        code = getattr(getattr(cur, "response", None), "status_code", None)
        if code in (401, 403):
            return code
        if type(cur).__name__ == "GatedRepoError":
            return 403
        cur = cur.__cause__ or cur.__context__
    return None


def fetch(job: dict) -> dict:
    """Downloads each repository's files (filtered by `allow`), reporting bytes against the total it will fetch. An
    entry with `dir` goes into that folder (`local_dir`) instead of the shared cache: an add-on's partial download,
    which the core checks before keeping anything.

    The core hands the account's token in `HF_TOKEN` for a gated download only. Every OVS process sets
    HF_HUB_DISABLE_IMPLICIT_TOKEN, which makes huggingface_hub ignore the environment too, so the token goes to it as an
    argument. A refusal (401/403) raises HubRefused, which `main` reports as data."""
    from fnmatch import fnmatch

    from huggingface_hub import HfApi, snapshot_download

    token = os.environ.get("HF_TOKEN") or None
    api = HfApi(token=token)
    plans = []
    total = 0
    for f in job.get("files", []):
        try:
            info = api.model_info(f["repo"], revision=f.get("revision"), files_metadata=True)
        except Exception as e:  # noqa: BLE001 - a refusal is reported as data, anything else goes on
            status = _refusal_status(e)
            if status:
                raise HubRefused(f["repo"], status) from None
            raise
        allow = f.get("allow") or []
        size = sum(
            (s.size or 0)
            for s in info.siblings or []
            if not allow or any(fnmatch(s.rfilename, a) for a in allow)
        )
        plans.append((f, size))
        total += size
    hub = Path(os.environ.get("HF_HOME", Path.home() / ".cache" / "huggingface")) / "hub"
    say(message=f"Downloading {total / 1e9:.1f} GB of model files")

    done_before = 0
    for f, size in plans:
        # `dir`: into that folder (an add-on's partial download), not the shared cache.
        target = f.get("dir")
        folder = Path(target) if target else hub / ("models--" + f["repo"].replace("/", "--"))
        start = _dir_size(folder)
        stop = threading.Event()

        def watch() -> None:
            while not stop.wait(1.0):
                got = max(0, _dir_size(folder) - start)
                if total:
                    say(progress=round(min(0.99, (done_before + min(got, size)) / total), 4))

        t = threading.Thread(target=watch, daemon=True)
        t.start()
        try:
            extra = {"local_dir": target} if target else {}
            got = snapshot_download(
                f["repo"],
                revision=f.get("revision"),
                allow_patterns=f.get("allow") or None,
                max_workers=8,
                token=token,
                **extra,
            )
        except Exception as e:  # noqa: BLE001
            status = _refusal_status(e)
            if status:
                raise HubRefused(f["repo"], status) from None
            raise
        finally:
            stop.set()
            t.join()
        _check_hashes(f["repo"], got, f.get("sha256") or {})
        done_before += size
        if total:
            say(progress=round(done_before / total, 4))
    return {"bytes": total}


def _check_hashes(repo: str, folder, sha256: dict) -> None:
    """Each file `sha256` names is in `folder` with that hash. One that is not is deleted (its bytes too, where the
    cache keeps them beside the snapshot), so that it is never loaded and the next install fetches it again."""
    import hashlib

    for name, want in sha256.items():
        path = Path(folder) / name
        if not path.is_file():
            raise RuntimeError(f"{repo} did not send {name}.")
        h = hashlib.sha256()
        with path.open("rb") as f:
            while chunk := f.read(1 << 22):
                h.update(chunk)
        if h.hexdigest() != want.lower():
            real = path.resolve()
            path.unlink(missing_ok=True)
            real.unlink(missing_ok=True)
            raise RuntimeError(f"{name} of {repo} is not the file its entry names (another SHA-256), so it was deleted.")


def _model(job: dict) -> dict:
    """What a runner gets as `model` (runners/__init__.py): `files` is the job's `modelFiles` ({repo: revision})."""
    return {
        "repo": job.get("repo"),
        "revision": job.get("revision"),
        "remoteCode": bool(job.get("remoteCode")),
        "files": dict(job.get("modelFiles") or {}),
    }


def smoke(job: dict) -> dict:
    from ovs_engine.runners import load

    out = Path(job["out"])
    out.mkdir(parents=True, exist_ok=True)
    return load(job["runner"]).smoke(_model(job), out, Report())


def generate(job: dict) -> dict:
    if job.get("runner"):
        from ovs_engine.runners import load

        out = Path(job["out"])
        out.mkdir(parents=True, exist_ok=True)
        started = time.time()
        result = load(job["runner"]).generate(_model(job), job.get("inputs", {}), out, Report())
        say(message=f"Done in {time.time() - started:.0f} s")
        return _with_engine(result)
    return _made(_adapter(job), job)


def _adapter(job: dict):
    """The recipe's adapter.py as a module, its environment set as the job says."""
    if job.get("offline"):
        # Before anything imports huggingface_hub: it reads this once.
        os.environ["HF_HUB_OFFLINE"] = "1"
        os.environ["OVS_MODEL_FILES"] = json.dumps(job.get("modelFiles") or {})
    # A collection entry: this PC's build of it may have its own adapter file and settings (util.build_settings).
    os.environ["OVS_BUILD_SETTINGS"] = json.dumps(job.get("settings") or {})
    recipe_dir = Path(job["recipe"])
    name = job.get("adapter") or "adapter.py"
    module = "ovs_recipe_" + job["model"].replace("-", "_").replace(".", "_")
    spec = importlib.util.spec_from_file_location(module, recipe_dir / name)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"no {name} in {recipe_dir}")
    adapter = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(adapter)
    return adapter


def _made(adapter, job: dict) -> dict:
    out = Path(job["out"])
    out.mkdir(parents=True, exist_ok=True)
    started = time.time()
    try:
        result = adapter.generate(job.get("inputs", {}), out, Report())
    except Exception as e:
        if job.get("offline") and _blocked_download(e):
            raise RuntimeError(
                f"tried to download something the recipe does not list ({e}). Add its repository or files to the "
                "recipe's files (the user is asked again), or load it with ovs_engine.util.model_dir(repo)."
            ) from e
        raise
    say(message=f"Done in {time.time() - started:.0f} s")
    return _with_engine(result)


def _with_engine(result):
    """The result with the engine versions (the recipe card's source); anything but a dict comes back as it is."""
    from ovs_engine.runners import engine_versions

    return {**result, "engine": engine_versions()} if isinstance(result, dict) else result


def _blocked_download(e: BaseException) -> bool:
    """An error from huggingface_hub (or a library on it) because a run tried to download while offline."""
    seen: set[int] = set()
    cur: BaseException | None = e
    while cur is not None and id(cur) not in seen:
        seen.add(id(cur))
        name = type(cur).__name__
        text = str(cur).lower()
        if name in ("LocalEntryNotFoundError", "OfflineModeIsEnabled") or "offline mode" in text or "hf_hub_offline" in text:
            return True
        cur = cur.__cause__ or cur.__context__
    return False


def serve() -> int:
    """One SAM model kept loaded; each line is one request, each answer one line. Errors answer and go on."""
    from PIL import Image

    from ovs_engine.runners import sam_mask

    model: dict | None = None
    loaded = None
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            req = json.loads(line)
            op = req.get("op")
            if op == "quit":
                break
            if op == "load":
                model = _model(req)
                loaded = sam_mask._load(model)
                say(ready=True)
            elif op == "pick":
                if loaded is None or model is None:
                    raise RuntimeError("no model loaded")
                image = Image.open(req["image"]).convert("RGB")
                pts = req.get("points") or []
                points = [[float(p["x"]), float(p["y"])] for p in pts] or None
                labels = [1 if p.get("keep", True) else 0 for p in pts] or None
                box = [float(v) for v in req["box"]] if req.get("box") else None
                sam_mask.mask_of(model, image, box, points, labels, loaded=loaded).save(req["out"])
                say(mask=req["out"])
            else:
                raise RuntimeError(f"unknown op {op!r}")
        except Exception as e:  # noqa: BLE001 - one bad request does not end the session
            traceback.print_exc(file=sys.stderr)
            say(error=str(e) or e.__class__.__name__)
    return 0


def _as_fresh() -> None:
    """Between two calls of a kept adapter: the last call's garbage and cached GPU memory go, and the global random
    generators are seeded anew, as a new process seeds them: a call that sets no seed does not go on from (or repeat) the
    one before."""
    import gc
    import random

    gc.collect()
    random.seed()
    numpy = sys.modules.get("numpy")
    if numpy is not None:
        numpy.random.seed()
    torch = sys.modules.get("torch")
    if torch is not None:
        torch.seed()  # every device
        if torch.cuda.is_initialized():
            torch.cuda.empty_cache()


def keep(stdin=None) -> int:
    """One adapter, loaded once: a job per line until stdin ends or a job fails."""
    from ovs_engine.util import private_stdin

    adapter = None
    for line in stdin or private_stdin():
        if not line.strip():
            continue
        job = json.loads(line)
        try:
            if adapter is None:
                adapter = _adapter(job)
            else:
                _as_fresh()
            say(result=_made(adapter, job), call=job.get("call"))
        except Exception as e:  # noqa: BLE001 - what a failed call left behind is unknown: the process ends
            traceback.print_exc(file=sys.stderr)
            say(error=_words(e), call=job.get("call"))
            return 1
    return 0


def _words(e: BaseException) -> str:
    msg = str(e) or e.__class__.__name__
    if "out of memory" in msg.lower():
        msg = "The GPU ran out of memory. Close other GPU apps or pick a smaller size, then try again."
    return msg


def main(argv: list[str]) -> int:
    if len(argv) >= 2 and argv[1] == "keep":
        return keep()
    if len(argv) >= 2 and argv[1] == "serve":
        return serve()
    if len(argv) >= 2 and argv[1] == "engine":
        from ovs_engine import engine

        return engine.main()
    from ovs_engine import imports

    commands = {"fetch": fetch, "generate": generate, "imports": imports.check, "smoke": smoke}
    if len(argv) < 2 or argv[1] not in commands:
        say(error="usage: python -m ovs_engine fetch|generate|imports|smoke < job.json, or keep|serve|engine")
        return 2
    try:
        job = json.loads(sys.stdin.read() or "{}")
        result = commands[argv[1]](job)
        say(result=result)
        return 0
    except HubRefused as e:
        # No traceback and no library text: its message can carry a URL. The core words the answer.
        say(error=str(e), gated={"repo": e.repo, "status": e.status})
        return 1
    except Exception as e:  # noqa: BLE001 - every failure is reported to the core as one line
        traceback.print_exc(file=sys.stderr)
        say(error=_words(e))
        return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv))
