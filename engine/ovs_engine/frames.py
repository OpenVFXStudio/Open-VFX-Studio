"""Image and video in/out for runners, through OVS's own ffmpeg (OVS_FFMPEG)."""

from __future__ import annotations

import json
import os
import subprocess
from pathlib import Path

from ovs_engine.util import ffmpeg

# ffmpeg's quick arithmetic between YUV and RGB rounds down, one to three levels each way.
_EXACT = "flags=bicubic+accurate_rnd+full_chroma_int"
_NO_WINDOW = 0x08000000 if os.name == "nt" else 0
IMAGE_EXT = {".png", ".jpg", ".jpeg", ".webp", ".bmp", ".gif", ".tif", ".tiff"}


def is_image(path: str) -> bool:
    return Path(path).suffix.lower() in IMAGE_EXT


# Takes the word on its colours off a PNG (UNLABELLED, crates/ovs-media/src/colour.rs): a browser shows one that says
# "BT.709's curve", as ffmpeg writes it, darker than the video.
_UNLABELLED = "setparams=color_primaries=unknown:color_trc=unknown"


def _run(args: list[str]) -> subprocess.CompletedProcess:
    out = subprocess.run([ffmpeg(), "-nostdin", "-hide_banner", "-loglevel", "error", *args], capture_output=True, check=False, creationflags=_NO_WINDOW)
    if out.returncode != 0:
        raise RuntimeError(out.stderr.decode(errors="replace").strip()[:400] or "ffmpeg failed")
    return out


def pattern(folder: Path) -> str:
    """`folder/%05d.png` for ffmpeg: a % in the folder's own name is written %% (a project named "100% ..." works)."""
    return str(folder).replace("%", "%%") + os.sep + "%05d.png"


def to_709(codec: list[str]) -> list[str]:
    """The arguments that write RGB frames as BT.709 with every tag set (crates/ovs-media/src/colour.rs): without them
    ffmpeg writes BT.601 values and says nothing, which every player of an HD file reads as BT.709."""
    tags = "range=tv:colorspace=bt709:color_primaries=bt709:color_trc=bt709"
    args = ["-vf", f"scale=out_color_matrix=bt709:out_range=tv:{_EXACT},format=yuv420p,setparams={tags}"]
    if codec[1] == "libopenh264" or codec[1].startswith("h264_"):
        # Not every H.264 encoder writes what its frames say.
        h264 = "video_full_range_flag=0:colour_primaries=1:transfer_characteristics=1:matrix_coefficients=1"
        args += ["-bsf:v", f"h264_metadata={h264}"]
    return args


def _ffprobe(path: str, entries: str) -> dict:
    """The first video stream's `entries` (ffprobe next to OVS's ffmpeg); empty when it cannot be read."""
    probe = str(Path(ffmpeg()).with_name("ffprobe" + Path(ffmpeg()).suffix))
    out = subprocess.run(
        [probe, "-v", "error", "-select_streams", "v:0", "-show_entries", f"stream={entries}", "-of", "json", path],
        capture_output=True,
        check=False,
        creationflags=_NO_WINDOW,
    )
    try:
        return json.loads(out.stdout)["streams"][0]
    except Exception:  # noqa: BLE001 - unreadable: whatever reads it next says what is wrong
        return {}


def reader(path: str) -> str:
    """The filter that turns a video's frames into RGB as players and the render do: exactly, HD video without a colour
    tag as BT.709, where ffmpeg takes every picture without a tag for BT.601, and an HDR recording as the natural BT.709
    the render makes of it, with the very filter of the render (OVS_READ_HLG, OVS_READ_PQ from the core). The same rules:
    `is_untagged_hd` and `hdr_of`, crates/ovs-media/src/probe.rs."""
    s = _ffprobe(path, "width,height,pix_fmt,color_space,color_transfer,color_primaries:stream_tags=alpha_mode")
    hdr = {"arib-std-b67": "OVS_READ_HLG", "smpte2084": "OVS_READ_PQ"}.get(s.get("color_transfer", ""))
    wide = s.get("color_space", "").startswith("bt2020") and s.get("color_primaries", "unknown") in ("bt2020", "unknown")
    if hdr and wide and os.environ.get(hdr):
        return os.environ[hdr]
    alpha = s.get("pix_fmt", "").startswith("yuva") or any(k.lower() == "alpha_mode" and v == "1" for k, v in s.get("tags", {}).items())
    yuv = s.get("pix_fmt", "").startswith(("yuv", "nv", "p0"))
    untagged = s.get("color_space", "unknown") in ("unknown", "unspecified", "reserved")
    hd = s.get("width", 0) >= 1280 or s.get("height", 0) >= 720
    matrix = "in_color_matrix=bt709:" if hd and yuv and untagged and not alpha else ""
    return f"scale={matrix}{_EXACT}"


def fps_of(path: str) -> float:
    """The video's frame rate (ffprobe next to OVS's ffmpeg)."""
    try:
        num, den = _ffprobe(path, "r_frame_rate")["r_frame_rate"].split("/")
        return float(num) / float(den or 1)
    except Exception:  # noqa: BLE001 - unreadable rate: a common default
        return 30.0


def decode(path: str, folder: Path) -> tuple[list[Path], float]:
    """Every frame of a video as PNG files in `folder`, and its frame rate."""
    folder.mkdir(parents=True, exist_ok=True)
    _run(["-i", path, "-vf", f"{reader(path)},{_UNLABELLED}", "-vsync", "0", pattern(folder)])
    return sorted(folder.glob("*.png")), fps_of(path)


def _of_core(read: dict) -> tuple[list[str], str]:
    """The core's own read of a recording that stands still (`source.read`, crates/ovs-core/src/models/reads.rs): where it
    starts, and the filters that leave the frames asked for."""
    return ["-ss", read["ss"], "-t", read["t"]], ",".join([*read["filters"], "setpts=PTS-STARTPTS"])


def decode_range(path: str, from_sec: float, to_sec: float, fps: float, folder: Path, read: dict | None = None) -> list[Path]:
    """Source seconds from_sec..to_sec as PNG frames at `fps`, read the way the render reads a clip (`-ss`/`-t` before
    the input, then `fps=`), so frame k is the render's frame at from_sec + k / fps, also for variable-rate video. `read`: the source's, when the
    core gave one."""
    folder.mkdir(parents=True, exist_ok=True)
    if is_image(path):
        _run(["-i", path, "-frames:v", "1", str(folder / "00001.png")])
    else:
        at, grid = ["-ss", f"{max(0.0, from_sec):.6f}", "-t", f"{max(0.0, to_sec - from_sec):.6f}"], f"fps={fps}"
        if read:
            at, grid = _of_core(read)
        _run([*at, "-i", path, "-vf", f"{grid},{reader(path)},{_UNLABELLED}", pattern(folder)])
    return sorted(folder.glob("*.png"))


def frame_at(path: str, sec: float, dest: Path, read: dict | None = None) -> Path:
    """One frame of a video at `sec` (or the image itself) as a PNG. `read`: the source's, when the core gave one."""
    if is_image(path):
        _run(["-i", path, "-frames:v", "1", str(dest)])
    elif read:
        at, grid = _of_core(read)
        _run([*at, "-i", path, "-vf", f"{grid},{reader(path)},{_UNLABELLED}", "-frames:v", "1", str(dest)])
    else:
        _run(["-ss", f"{max(0.0, sec):.3f}", "-i", path, "-vf", f"{reader(path)},{_UNLABELLED}", "-frames:v", "1", str(dest)])
    return dest
