"""Helpers adapters share: the GPU device, a diffusers step callback that reports progress, OVS's ffmpeg, and where
an agent-made model's allowed files are."""

from __future__ import annotations

import json
import os
import subprocess
from pathlib import Path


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


def read_audio_16k(path: str):
    """Any audio or video file → mono float32 samples at 16 kHz, decoded by OVS's ffmpeg."""
    import numpy as np

    flags = 0x08000000 if os.name == "nt" else 0  # CREATE_NO_WINDOW
    out = subprocess.run(
        [ffmpeg(), "-nostdin", "-hide_banner", "-loglevel", "error", "-i", path, "-vn", "-ac", "1", "-ar", "16000", "-f", "f32le", "-"],
        capture_output=True,
        check=False,
        creationflags=flags,
    )
    if out.returncode != 0:
        raise RuntimeError(f"Could not read the audio: {out.stderr.decode(errors='replace').strip()[:300]}")
    return np.frombuffer(out.stdout, dtype=np.float32)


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
