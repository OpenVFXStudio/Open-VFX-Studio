"""Image and video in/out for runners, through OVS's own ffmpeg (OVS_FFMPEG)."""

from __future__ import annotations

import json
import os
import subprocess
from pathlib import Path

from ovs_engine.util import ffmpeg

_NO_WINDOW = 0x08000000 if os.name == "nt" else 0
IMAGE_EXT = {".png", ".jpg", ".jpeg", ".webp", ".bmp", ".gif", ".tif", ".tiff"}


def is_image(path: str) -> bool:
    return Path(path).suffix.lower() in IMAGE_EXT


def _run(args: list[str]) -> subprocess.CompletedProcess:
    out = subprocess.run([ffmpeg(), "-nostdin", "-hide_banner", "-loglevel", "error", *args], capture_output=True, check=False, creationflags=_NO_WINDOW)
    if out.returncode != 0:
        raise RuntimeError(out.stderr.decode(errors="replace").strip()[:400] or "ffmpeg failed")
    return out


def pattern(folder: Path) -> str:
    """`folder/%05d.png` for ffmpeg: a % in the folder's own name is written %% (a project named "100% ..." works)."""
    return str(folder).replace("%", "%%") + os.sep + "%05d.png"


def fps_of(path: str) -> float:
    """The video's frame rate (ffprobe next to OVS's ffmpeg)."""
    probe = str(Path(ffmpeg()).with_name("ffprobe" + Path(ffmpeg()).suffix))
    out = subprocess.run(
        [probe, "-v", "error", "-select_streams", "v:0", "-show_entries", "stream=r_frame_rate", "-of", "json", path],
        capture_output=True,
        check=False,
        creationflags=_NO_WINDOW,
    )
    try:
        num, den = json.loads(out.stdout)["streams"][0]["r_frame_rate"].split("/")
        return float(num) / float(den or 1)
    except Exception:  # noqa: BLE001 - unreadable rate: a common default
        return 30.0


def decode(path: str, folder: Path) -> tuple[list[Path], float]:
    """Every frame of a video as PNG files in `folder`, and its frame rate."""
    folder.mkdir(parents=True, exist_ok=True)
    _run(["-i", path, "-vsync", "0", pattern(folder)])
    return sorted(folder.glob("*.png")), fps_of(path)


def decode_range(path: str, from_sec: float, to_sec: float, fps: float, folder: Path) -> list[Path]:
    """Source seconds from_sec..to_sec as PNG frames at `fps`, read the way the render reads a clip (`-ss`/`-t` before
    the input, then `fps=`), so frame k is the render's frame at from_sec + k / fps, also for variable-rate video."""
    folder.mkdir(parents=True, exist_ok=True)
    if is_image(path):
        _run(["-i", path, "-frames:v", "1", str(folder / "00001.png")])
    else:
        _run(["-ss", f"{max(0.0, from_sec):.6f}", "-t", f"{max(0.0, to_sec - from_sec):.6f}", "-i", path, "-vf", f"fps={fps}", pattern(folder)])
    return sorted(folder.glob("*.png"))


def frame_at(path: str, sec: float, dest: Path) -> Path:
    """One frame of a video at `sec` (or the image itself) as a PNG."""
    if is_image(path):
        _run(["-i", path, "-frames:v", "1", str(dest)])
    else:
        _run(["-ss", f"{max(0.0, sec):.3f}", "-i", path, "-frames:v", "1", str(dest)])
    return dest
