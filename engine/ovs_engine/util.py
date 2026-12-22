"""Helpers adapters share: the GPU device, a diffusers step callback that reports progress, OVS's ffmpeg, and where
an agent-made model's allowed files are."""

from __future__ import annotations

import json
import os
import struct
import subprocess
import sys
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


def device() -> str:
    """`cuda`, `mps`, else `cpu`: OVS offers a model on a PC with no GPU it can use only where its recipe says it runs
    on the CPU, so reaching the CPU here is meant."""
    import torch

    if torch.cuda.is_available():
        return "cuda"
    if getattr(torch.backends, "mps", None) and torch.backends.mps.is_available():
        return "mps"
    return "cpu"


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
    from huggingface_hub import snapshot_download

    rev = files[repo] or None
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
