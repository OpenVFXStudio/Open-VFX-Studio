"""Image and video in/out for runners, through OVS's own ffmpeg (OVS_FFMPEG)."""

from __future__ import annotations

import json
import math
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


def _asked(path: str, entries: str) -> dict:
    """What ffprobe (next to OVS's ffmpeg) says of the file and its first video stream; empty when it cannot be read."""
    probe = str(Path(ffmpeg()).with_name("ffprobe" + Path(ffmpeg()).suffix))
    out = subprocess.run(
        [probe, "-v", "error", "-select_streams", "v:0", "-show_entries", entries, "-of", "json", path],
        capture_output=True,
        check=False,
        creationflags=_NO_WINDOW,
    )
    try:
        return json.loads(out.stdout)
    except Exception:  # noqa: BLE001 - unreadable: whatever reads it next says what is wrong
        return {}


def _ffprobe(path: str, entries: str) -> dict:
    """The first video stream's `entries`; empty when it cannot be read."""
    return next(iter(_asked(path, f"stream={entries}").get("streams", [])), {})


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


def _number(said: str | None) -> float:
    """A rate ("30000/1001") or a time as ffprobe writes it; 0 when it says none."""
    try:
        num, _, den = str(said).partition("/")
        return float(num) / float(den or 1)
    except (ValueError, ZeroDivisionError):
        return 0.0


def fps_of(path: str) -> float:
    """The video's frame rate, as its header says it."""
    return _number(_ffprobe(path, "r_frame_rate").get("r_frame_rate")) or 30.0


def _even_rate(said: str, times: list[float]) -> str:
    """The rate to put pictures on that come at `times`: the header's, unless it is a high one that they do not keep (what
    a browser records says 1000 a second)."""
    rate = _number(said)
    gaps = sorted(b - a for a, b in zip(times, times[1:]) if b > a)
    usual = gaps[len(gaps) // 2] if gaps else 0.0
    if rate > 60 and usual > 1.5 / rate:
        return str(min(60, max(1, round(1 / usual))))
    return said if rate else "30"


def _uneven(path: str) -> tuple[str, int] | None:
    """For a video whose pictures do not each stand one frame (a recording of slides or of a still window): the rate of an
    even grid, and how many frames of it the file lasts. Only one with a changing rate, or of a format that does not say, is
    looked through: `Probe::sparse`, crates/ovs-media/src/probe.rs."""
    said = _asked(path, "stream=r_frame_rate,avg_frame_rate:format=format_name,start_time,duration")
    stream, file = next(iter(said.get("streams", [])), {}), said.get("format", {})
    rate, avg, kind = _number(stream.get("r_frame_rate")), _number(stream.get("avg_frame_rate")), file.get("format_name", "")
    changing = rate and avg and abs(rate - avg) / rate > 0.005
    if not changing and "matroska" not in kind and kind != "gif":
        return None
    start = _number(file.get("start_time"))
    packets = _asked(path, "packet=pts_time,flags").get("packets", [])
    # What a cut left out of the film is in the file still, marked D.
    times = sorted(_number(p["pts_time"]) - start for p in packets if "pts_time" in p and "D" not in p.get("flags", ""))
    if not times:
        return None
    grid = _even_rate(stream.get("r_frame_rate", ""), times)
    one = 1 / _number(grid)
    lasts = _number(file.get("duration"))
    # Slides that stand equally long make a rate of their own, like one in 4 seconds: the file may end long before the last
    # has stood that long, and then the grid is finer.
    if one > 0.1 and times[-1] < lasts < times[-1] + one - 0.1:
        n = math.ceil(10 * one)
        num, _, den = grid.partition("/")
        grid, one = f"{int(num) * n}/{den or 1}", one / n
    end = max(lasts, times[-1] + one)
    even = rate == _number(grid) and all(abs(t - times[0] - k * one) <= one / 2 for k, t in enumerate(times))
    if even and end - times[-1] - one <= max(0.1, one):
        return None
    return grid, max(1, round(end / one))


def decode(path: str, folder: Path) -> tuple[list[Path], float]:
    """Every frame of a video as PNG files in `folder`, and its frame rate. One whose pictures stand unevenly comes on an
    even grid, each picture for as long as it stands, so that the frames last as long as the file. Every runner reads a
    person's whole video with this."""
    folder.mkdir(parents=True, exist_ok=True)
    graph, uneven = f"{reader(path)},{_UNLABELLED}", _uneven(path)
    if uneven:
        rate, frames = uneven
        # (pass: a last picture that ends before half a frame of the grid is over would be left out else.)
        grid = f"settb=1/30000,fps={rate}:start_time=0:eof_action=pass,tpad=stop_mode=clone:stop=-1"
        _run(["-i", path, "-vf", f"{graph},{grid}", "-frames:v", str(frames), pattern(folder)])
        return sorted(folder.glob("*.png")), _number(rate)
    _run(["-i", path, "-vf", graph, "-vsync", "0", pattern(folder)])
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
