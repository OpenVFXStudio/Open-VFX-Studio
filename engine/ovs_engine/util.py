"""Helpers adapters share: the GPU device, a diffusers step callback that reports progress, OVS's ffmpeg, and where
an agent-made model's allowed files are."""

from __future__ import annotations

import importlib.util
import io
import json
import os
import pickle
import struct
import subprocess
import sys
import zipfile
from pathlib import Path
from typing import TextIO


def private_stdin() -> TextIO:
    """The process's stdin as a private descriptor, with fd 0 itself pointed at the null device. On Windows a blocking
    read holds the C runtime's lock on its descriptor: a library that touches fd 0 on a run's thread (importing numpy,
    as torch does) waited on that lock until the next request line came. And a program started by a model's code
    (ffmpeg) does not read the requests: only the caller does."""
    fd = os.dup(sys.stdin.fileno())
    null = os.open(os.devnull, os.O_RDONLY)
    os.dup2(null, sys.stdin.fileno())  # on Windows also points the process's standard input handle at NUL
    os.close(null)
    return open(fd, "r", encoding="utf-8")


# How torch says that the GPU's memory is full: NVIDIA's words, which a Mac shares ("MPS backend out of memory"), and a
# Mac's for one tensor larger than its GPU takes ("Invalid buffer size: 40.00 GiB").
_NO_ROOM = ("out of memory", "invalid buffer size")


def error_words(e: BaseException) -> str:
    """What a failed run says of `e`. OVS knows a full GPU by "out of memory" in it."""
    msg = str(e) or e.__class__.__name__
    if any(words in msg.lower() for words in _NO_ROOM):
        return "The GPU ran out of memory. Close other GPU apps or pick a smaller size, then try again."
    return msg


def device_of(torch) -> str:
    """The device of this `torch`: `cuda`, `mps` (a Mac with Apple Silicon), else `cpu`."""
    if torch.cuda.is_available():
        return "cuda"
    mps = getattr(getattr(torch, "backends", None), "mps", None)
    return "mps" if mps and mps.is_available() else "cpu"


def device() -> str:
    """`cuda`, `mps`, else `cpu`: OVS offers a model on a PC with no GPU it can use only where its recipe says it runs
    on the CPU, so reaching the CPU here is meant."""
    import torch

    return device_of(torch)


def dtype():
    """The number format models compute in on this backend: bfloat16 on a CUDA card that has it (else float16),
    float16 on MPS, float32 on the CPU (half precision is slow or missing there)."""
    import torch

    dev = device()
    if dev == "cuda":
        return torch.bfloat16 if torch.cuda.is_bf16_supported() else torch.float16
    if dev == "mps":
        return torch.float16
    return torch.float32


def step_callback(report, steps: int, lo: float = 0.1, hi: float = 0.95):
    """A diffusers `callback_on_step_end` moving progress from `lo` to `hi` over `steps`."""

    step = getattr(report, "step", None)  # timing (spec 2026-12-19-model-speed-design.md in ovs-dev)

    def cb(pipe, i, t, kw):  # noqa: ARG001 - diffusers' signature
        report.progress(lo + (hi - lo) * (i + 1) / max(1, steps))
        if callable(step):
            step()
        return kw

    return cb


def ffmpeg() -> str:
    """OVS's own ffmpeg (the core passes it in OVS_FFMPEG); never one from pip."""
    p = os.environ.get("OVS_FFMPEG")
    if not p:
        raise RuntimeError("OVS did not pass its ffmpeg (OVS_FFMPEG).")
    return p


def screen_first() -> None:
    """Windows gives the card to every program in turn, and a model's work comes in long pieces: a window that is drawn
    meanwhile (OVS's preview, any other) stood still for up to a second. The engine asks to come after them. It loses
    nothing while nobody else wants the card."""
    if os.name != "nt":
        return
    import ctypes
    from ctypes import wintypes

    below_normal = 1  # D3DKMT_SCHEDULINGPRIORITYCLASS_BELOW_NORMAL
    try:
        me = ctypes.windll.kernel32.GetCurrentProcess
        me.restype = wintypes.HANDLE
        ctypes.windll.gdi32.D3DKMTSetProcessSchedulingPriorityClass(wintypes.HANDLE(me()), below_normal)
    except (AttributeError, OSError):
        pass  # a Windows without it: as before


OLD_ENCODER = "libopenh264"
# In the order of crates/ovs-media/src/encoders.rs; mpeg4 works everywhere.
_H264 = (
    ("-c:v", "h264_videotoolbox"),
    ("-c:v", "h264_nvenc"),
    ("-c:v", "h264_qsv"),
    ("-c:v", "h264_amf"),
    ("-c:v", "h264_mf"),
    ("-c:v", "mpeg4"),
)
_encoder: list[str] = []


def _h264() -> str:
    """The H.264 encoder that works here, tried once."""
    if not _encoder:
        flags = 0x08000000 if os.name == "nt" else 0  # CREATE_NO_WINDOW
        sample = ["-nostdin", "-loglevel", "error", "-f", "lavfi", "-i", "color=black:s=256x256", "-frames:v", "1"]
        for codec in _H264:
            done = subprocess.run([ffmpeg(), *sample, *codec, "-f", "null", "-"], capture_output=True, check=False, creationflags=flags)
            if done.returncode == 0:
                break
        _encoder.append(codec[1])
    return _encoder[0]


def keep_old_encoder() -> None:
    """Connections that agents wrote up to 0.1.9 may ask for `libopenh264`, which OVS's ffmpeg had then. It has it no
    more: where OVS's ffmpeg is started with that name, it gets the encoder that works here."""
    start = subprocess.Popen.__init__
    if getattr(start, "old_encoder", False):
        return

    def init(self, args, *more, **named):
        if isinstance(args, (list, tuple)) and OLD_ENCODER in args and str(args[0]) == os.environ.get("OVS_FFMPEG"):
            args = [_h264() if a == OLD_ENCODER else a for a in args]
        start(self, args, *more, **named)

    init.old_encoder = True  # type: ignore[attr-defined]
    subprocess.Popen.__init__ = init  # type: ignore[method-assign]


KEEP_PLACE = "aresample=async=1:min_comp=0.002:first_pts=0"


def read_audio(path: str):
    """Any audio or video file → (float32 samples of the shape (n, channels), its own rate), decoded by OVS's ffmpeg;
    sound that starts later than the picture keeps its place."""
    import numpy as np

    flags = 0x08000000 if os.name == "nt" else 0  # CREATE_NO_WINDOW
    done = subprocess.run(
        [ffmpeg(), "-nostdin", "-hide_banner", "-loglevel", "error", "-i", path, "-vn", "-af", KEEP_PLACE, "-c:a", "pcm_f32le", "-f", "wav", "-"],
        capture_output=True,
        check=False,
        creationflags=flags,
    )
    wav, at, form = done.stdout, 12, None
    while done.returncode == 0 and at + 8 <= len(wav):
        name, size = wav[at : at + 4], int.from_bytes(wav[at + 4 : at + 8], "little")
        if name == b"fmt ":
            form = struct.unpack_from("<HI", wav, at + 10)  # channels, samples per second
        elif name == b"data" and form:  # the rest: ffmpeg cannot go back to write its size into a pipe
            channels, rate = form
            whole = (len(wav) - at - 8) // (4 * channels) * channels
            return np.frombuffer(wav, "<f4", whole, at + 8).reshape(-1, channels).copy(), rate
        at += 8 + size + size % 2
    why = done.stderr.decode("utf-8", "replace").strip().splitlines()
    raise RuntimeError(f"no sound could be read from {Path(path).name}" + (f": {why[-1]}" if why else ""))


def read_audio_16k(path: str):
    """Any audio or video file → mono float32 samples at 16 kHz, decoded by OVS's ffmpeg.

    Sound that starts later than the picture keeps its place (the core's KEEP_PLACE, ovs-media sound_place.rs).
    """
    import numpy as np

    flags = 0x08000000 if os.name == "nt" else 0  # CREATE_NO_WINDOW
    out = subprocess.run(
        [ffmpeg(), "-nostdin", "-hide_banner", "-loglevel", "error", "-i", path, "-vn", "-af", KEEP_PLACE, "-ac", "1", "-ar", "16000", "-f", "f32le", "-"],
        capture_output=True,
        check=False,
        creationflags=flags,
    )
    if out.returncode != 0:
        raise RuntimeError(f"Could not read the audio: {out.stderr.decode(errors='replace').strip()[:300]}")
    return np.frombuffer(out.stdout, dtype=np.float32)


def build_settings() -> dict:
    """What this PC's build of a collection entry hands to its adapter (`settings` in its recipe); else empty."""
    return json.loads(os.environ.get("OVS_BUILD_SETTINGS") or "{}") or {}


def model_dir(repo: str) -> Path:
    """The local folder of `repo`'s files, at the commit the user allowed (an agent-made model's recipe lists it).

    Load with it instead of the repository name: `Pipeline.from_pretrained(model_dir("org/name"))`. Runs are offline,
    so a repository the recipe does not list cannot be fetched.
    """
    files = json.loads(os.environ.get("OVS_MODEL_FILES") or "{}")
    if repo not in files:
        raise RuntimeError(f"{repo} is not in the recipe's files; add it there (the user is asked again).")
    return snapshot(repo, files[repo] or None)


def model_file(name: str) -> Path:
    """The file `name` of the recipe's `releases` (files its makers publish on GitHub). OVS fetched it, and looked at its
    SHA-256 before this run."""
    files = json.loads(os.environ.get("OVS_RELEASE_FILES") or "{}")
    if name not in files:
        raise RuntimeError(f"{name} is not one of the recipe's releases.")
    # Beside the Hugging Face cache, wherever the person keeps the models.
    file = Path(os.environ["HF_HOME"]).parent / "files" / files[name] / name
    if not file.is_file():
        raise RuntimeError(f"{name} is not there; install the model again.")
    return file


def snapshot(repo: str, rev: str | None) -> Path:
    """The local folder of `repo`'s files at `rev`, as OVS downloaded them; nothing is fetched."""
    from huggingface_hub import snapshot_download

    try:
        return Path(snapshot_download(repo_id=repo, revision=rev, local_files_only=True))
    except Exception as e:
        # huggingface_hub 2.x calls a snapshot incomplete when files the recipe left out (.gitattributes, other
        # weights) were never downloaded. OVS downloaded exactly the allowed files at this commit: use that folder.
        if type(e).__name__ != "IncompleteSnapshotError" or not rev:
            raise
        from huggingface_hub import constants

        snap = Path(constants.HF_HUB_CACHE) / ("models--" + repo.replace("/", "--")) / "snapshots" / rev
        if not snap.is_dir():
            raise
        return snap


def python_file(file: Path, name: str):
    """The Python file of a recipe as a module, called after the model `name`."""
    spec = importlib.util.spec_from_file_location("ovs_recipe_" + "".join(c if c.isalnum() else "_" for c in name), file)
    if spec is None or spec.loader is None or not file.is_file():
        raise RuntimeError(f"no {file.name} in {file.parent}")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class _Part:
    """What stands in for every object of a TorchScript file: only what it holds."""

    holds: dict = {}

    def __setstate__(self, holds):
        self.holds = holds


class _TorchScript(pickle.Unpickler):
    """The list of what a TorchScript file holds. Whatever it names becomes one of the few things here: nothing of it is
    imported, run or built."""

    def __init__(self, archive: zipfile.ZipFile):
        self.archive = archive
        self.root = next((n for n in archive.namelist() if n.endswith("/data.pkl")), "/data.pkl")[: -len("data.pkl")]
        super().__init__(io.BytesIO(archive.read(self.root + "data.pkl")))

    def find_class(self, module, name):
        if (module, name) == ("torch._utils", "_rebuild_tensor_v2"):
            return self.tensor
        if (module, name) == ("collections", "OrderedDict"):
            return dict
        if module == "torch.jit._pickle" and name in ("build_intlist", "build_doublelist", "build_boollist"):
            return list
        if module == "torch" and name in ("FloatStorage", "LongStorage"):
            return name
        if module.startswith("__torch__."):
            return _Part
        raise pickle.UnpicklingError(f"The weights file names {module}.{name}, which OVS does not read.")

    def persistent_load(self, stored):
        return stored

    def tensor(self, stored, start, size, steps, *_):
        import torch

        _, kind, key, *_ = stored
        numbers = torch.frombuffer(bytearray(self.archive.read(f"{self.root}data/{key}")), dtype=getattr(torch, kind[: -len("Storage")].lower()))
        return numbers[start:].as_strided(size, steps).clone()


def torchscript_weights(file: str | Path) -> dict:
    """The weights in a TorchScript file (.pt), by name. Such a file is a program: torch.jit.load would run what somebody
    else wrote, and torch.load(weights_only=True) refuses it. This only reads the numbers out of it."""
    found: dict = {}

    def walk(part: _Part, name: str) -> None:
        for key, value in part.holds.items():
            if isinstance(value, _Part):
                walk(value, f"{name}{key}.")
            elif hasattr(value, "shape"):
                found[name + key] = value

    with zipfile.ZipFile(file) as archive:
        walk(_TorchScript(archive).load(), "")
    return found
