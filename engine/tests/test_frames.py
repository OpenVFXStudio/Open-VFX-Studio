"""Video in and out keeps its colours (frames.py), with OVS's own ffmpeg."""

import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

from ovs_engine import frames
from ovs_engine.util import ffmpeg

COLOUR = (208, 40, 40)
UNKNOWN = "range=unknown:colorspace=unknown:color_primaries=unknown:color_trc=unknown"
SMPTE = "range=tv:colorspace=smpte170m:color_primaries=smpte170m:color_trc=smpte170m"


@unittest.skipUnless(os.environ.get("OVS_FFMPEG"), "needs OVS's ffmpeg (OVS_FFMPEG)")
class Colours(unittest.TestCase):
    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory(prefix="ovs 색 ")
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)

    def video(self, size: str, matrix: str, tags: str) -> str:
        out = self.tmp / f"{size}-{matrix}.mp4"
        graph = f"color=c=0xd02828:s={size}:r=10,format=rgb24,scale=out_color_matrix={matrix}:out_range=tv,format=yuv420p,setparams={tags}"
        args = [ffmpeg(), "-y", "-v", "error", "-f", "lavfi", "-i", graph, "-frames:v", "10", "-c:v", "mpeg4", "-q:v", "2", str(out)]
        subprocess.run(args, check=True)
        return str(out)

    def near(self, picture: Path, what: str) -> None:
        from PIL import Image

        got = Image.open(picture).convert("RGB").getpixel((20, 20))
        self.assertTrue(all(abs(a - b) <= 2 for a, b in zip(got, COLOUR)), f"{what}: {got}")
        # A browser would show a picture that says "BT.709's curve" darker than the video.
        self.assertFalse([w for w in (b"cICP", b"gAMA", b"cHRM", b"iCCP") if w in picture.read_bytes()[:200]], what)

    def test_frames_are_read_in_the_colours_players_show(self) -> None:
        for size, matrix, tags in [("1280x720", "bt709", UNKNOWN), ("640x360", "bt601", UNKNOWN), ("1280x720", "bt601", SMPTE)]:
            src = self.video(size, matrix, tags)
            what = f"{size} {matrix}"
            made, fps = frames.decode(src, self.tmp / what / "all")
            self.assertEqual((len(made), fps), (10, 10.0))
            self.near(made[0], what)
            self.near(frames.decode_range(src, 0.2, 0.6, 10, self.tmp / what / "part")[0], what)
            self.near(frames.frame_at(src, 0.5, self.tmp / what / "one.png"), what)

    def test_an_hdr_recording_is_read_with_the_renders_filter(self) -> None:
        graph = "color=c=gray:s=64x64:r=10,format=yuv420p10le,setparams=range=tv:colorspace=bt2020nc:color_primaries={}:color_trc={}"
        # Stands for the one the core hands over: it makes everything red.
        red = "format=rgb24,geq=r=208:g=40:b=40"
        os.environ.update(OVS_READ_HLG=red, OVS_READ_PQ=red)
        self.addCleanup(lambda: [os.environ.pop(k) for k in ("OVS_READ_HLG", "OVS_READ_PQ")])
        for primaries, transfer, hdr in [("bt2020", "arib-std-b67", True), ("bt2020", "smpte2084", True), ("bt709", "arib-std-b67", False), ("bt2020", "bt2020-10", False)]:
            src = self.tmp / f"{primaries}-{transfer}.mkv"
            args = [ffmpeg(), "-y", "-v", "error", "-f", "lavfi", "-i", graph.format(primaries, transfer), "-frames:v", "5", "-c:v", "ffv1", str(src)]
            subprocess.run(args, check=True)
            self.assertEqual(frames.reader(str(src)) == red, hdr, src.name)
        self.near(frames.frame_at(str(self.tmp / "bt2020-smpte2084.mkv"), 0.1, self.tmp / "hdr.png"), "hdr")

    def test_a_video_of_a_models_frames_says_its_colours(self) -> None:
        from PIL import Image

        from ovs_engine.generic import _encode

        dest = self.tmp / "clip.mp4"
        _encode([Image.new("RGB", (1280, 720), COLOUR)] * 5, 10, self.tmp, dest)
        probe = Path(ffmpeg()).with_name("ffprobe" + Path(ffmpeg()).suffix)
        entries = "stream=color_range,color_space,color_transfer,color_primaries"
        out = subprocess.run([str(probe), "-v", "error", "-show_entries", entries, "-of", "json", str(dest)], capture_output=True, check=True)
        self.assertEqual(
            json.loads(out.stdout)["streams"][0],
            {"color_range": "tv", "color_space": "bt709", "color_transfer": "bt709", "color_primaries": "bt709"},
        )
        self.near(frames.frame_at(str(dest), 0.1, self.tmp / "back.png"), "back")


@unittest.skipUnless(os.environ.get("OVS_FFMPEG"), "needs OVS's ffmpeg (OVS_FFMPEG)")
class Slides(unittest.TestCase):
    """A recording that stands still: the core says where the picture shown at a time begins, and it is read from there."""

    # As the core gives it for the seconds 19 to 23, and for the one picture at 11 s (crates/ovs-core/tests/vfx.rs).
    PART = {"ss": "0.966667", "t": "22.033333", "filters": ["setpts=PTS+round(0.966667/TB)", "settb=1/30000", "fps=30:start_time=0.966667", "tpad=stop_mode=clone:stop=661", "trim=start_pts=570:end_pts=690"]}
    ONE = {"ss": "0.966667", "t": "10.066667", "filters": ["setpts=PTS+round(0.966667/TB)", "settb=1/30000", "fps=30:start_time=0.966667", "tpad=stop_mode=clone:stop=302", "trim=start_pts=330:end_pts=331"]}

    def grey(self, picture: Path) -> int:
        """How bright the picture is, 0 to 255."""
        args = [ffmpeg(), "-v", "error", "-i", str(picture), "-vf", "scale=1:1:flags=area,format=gray", "-f", "rawvideo", "-"]
        return subprocess.run(args, check=True, capture_output=True).stdout[0]

    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory(prefix="ovs 슬라이드 ")
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)

    def video(self, name: str, *, kept: str = "1", rate: str = "30", sec: float = 23, sound: float = 0, codec: str = "mpeg4") -> str:
        """Dark for a second, grey for twenty, then bright; of its pictures only the `kept`."""
        out = str(self.tmp / name)
        vf = f"drawbox=enable='between(t,0.99,20.99)':color=0x787878:t=fill,drawbox=enable='gte(t,20.99)':color=0xE0E0E0:t=fill,select='{kept}'"
        args = [ffmpeg(), "-y", "-v", "error", "-f", "lavfi", "-i", f"color=0x202020:s=64x36:r={rate}:d={sec}"]
        if sound:
            args += ["-f", "lavfi", "-i", f"sine=d={sound}", "-c:a", "pcm_s16le"]
        subprocess.run([*args, "-vf", vf, "-fps_mode", "vfr", "-c:v", codec, "-g", "15", out], check=True)
        return out

    def test_a_whole_recording_keeps_its_length(self) -> None:
        # 91 pictures in 23 seconds, in a file that says how long each stands and in one that does not.
        for name in ("slides.mkv", "slides.mp4"):
            made, fps = frames.decode(self.video(name, kept="lte(n,30)+gte(n,630)"), self.tmp / name[-3:])
            self.assertEqual((len(made), fps), (690, 30.0), name)
            # At 0.5, 11 and 22 seconds, and on both sides of the two changes.
            shown = [self.grey(made[i]) for i in (15, 330, 660, 29, 30, 629, 630, 689)]
            slides = [0 if v < 70 else 1 if v < 170 else 2 for v in shown]
            self.assertEqual(slides, [0, 1, 2, 0, 1, 1, 2, 2], f"{name} {shown}")

    def test_the_last_slide_stands_until_the_sound_ends(self) -> None:
        made, fps = frames.decode(self.video("talk.mkv", kept="lte(n,30)", sound=5), self.tmp / "in")
        self.assertEqual((len(made), fps), (150, 30.0))
        self.assertTrue(70 < self.grey(made[149]) < 170)

    def test_slides_that_stand_equally_long_keep_their_length(self) -> None:
        # Pictures at 0, 4 and 8 seconds and an end at 8.04: the file's own rate is one picture in 4 seconds, and the cut-out
        # came out as long as 12.
        out = str(self.tmp / "equal.mp4")
        graph = "color=0x202020:s=64x36:r=25:d=8.04,drawbox=enable='between(t,3.99,7.99)':color=0x787878:t=fill,drawbox=enable='gte(t,7.99)':color=0xE0E0E0:t=fill"
        args = [ffmpeg(), "-y", "-v", "error", "-f", "lavfi", "-i", graph, "-vf", "select='not(mod(n,100))'", "-fps_mode", "passthrough"]
        subprocess.run([*args, "-c:v", "mpeg4", out], check=True)
        made, fps = frames.decode(out, self.tmp / "in")
        self.assertAlmostEqual(len(made) / fps, 8.04, delta=0.11)
        shown = [self.grey(made[int(t * fps)]) for t in (0, 3.8, 4.2, 7.8, 8.01)]
        self.assertEqual([0 if v < 70 else 1 if v < 170 else 2 for v in shown], [0, 0, 1, 1, 2], shown)

    def test_an_ordinary_video_is_read_as_it_was(self) -> None:
        # The same pictures, each once, and the rate its header says: also in Matroska, whose times are whole milliseconds.
        for name, rate, sound in [("a.mp4", "30", 0), ("b.mkv", "30000/1001", 0), ("c.mkv", "25", 4.05), ("d.mkv", "60", 0), ("e.mp4", "24000/1001", 4.6)]:
            src = self.video(name, rate=rate, sec=4, sound=sound, codec="ffv1" if name == "d.mkv" else "mpeg4")
            before = self.tmp / f"{name} before"
            before.mkdir()
            graph = f"{frames.reader(src)},{frames._UNLABELLED}"
            subprocess.run([ffmpeg(), "-v", "error", "-i", src, "-vf", graph, "-vsync", "0", frames.pattern(before)], check=True)
            made, fps = frames.decode(src, self.tmp / f"{name} now")
            num, _, den = rate.partition("/")
            self.assertEqual(fps, float(num) / float(den or 1), name)
            self.assertEqual([p.read_bytes() for p in made], [p.read_bytes() for p in sorted(before.glob("*.png"))], name)

    def test_a_rate_no_picture_keeps_is_not_taken(self) -> None:
        # What a browser records says 1000 a second.
        thirty = [round(k / 30, 3) for k in range(60)]
        self.assertEqual(frames._even_rate("1000/1", thirty), "30")
        self.assertEqual(frames._even_rate("30/1", [0.0, 5.0, 10.0]), "30/1")
        self.assertEqual(frames._even_rate("120/1", [k / 120 for k in range(60)]), "120/1")

    def test_the_slide_that_stands_there_is_read(self) -> None:
        folder, src = self.tmp, self.video("slides.mkv", kept="lte(n,30)+gte(n,630)")
        made = frames.decode_range(src, 19, 23, 30, folder / "in", self.PART)
        self.assertEqual(len(made), 120)
        shown = [self.grey(made[i]) for i in (0, 30, 59, 60, 119)]
        self.assertEqual([v > 170 for v in shown], [False, False, False, True, True], shown)
        self.assertLess(self.grey(frames.frame_at(src, 11, folder / "one.png", self.ONE)), 170)
