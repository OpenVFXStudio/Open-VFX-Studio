"""A connection written before 0.2.0 may ask OVS's ffmpeg for `libopenh264`, which it had then and has no more: it gets
the H.264 encoder that works on this computer."""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from ovs_engine import util

FFMPEG = os.environ.get("OVS_FFMPEG")
SOURCE = ["-y", "-loglevel", "error", "-f", "lavfi", "-i", "color=red:s=64x64:r=5:d=1"]


@unittest.skipUnless(FFMPEG, "needs OVS_FFMPEG")
class OldEncoderTest(unittest.TestCase):
    def setUp(self):
        util.keep_old_encoder()
        self.dir = tempfile.TemporaryDirectory(prefix="옛 연결부 ")
        self.addCleanup(self.dir.cleanup)
        self.out = Path(self.dir.name) / "a.mp4"

    def test_a_connection_that_names_it_goes_on_working(self):
        for call in (
            lambda a: subprocess.run(a, check=True),
            lambda a: subprocess.Popen(args=a).wait(),
            lambda a: subprocess.check_call(tuple(a)),
        ):
            call([FFMPEG, *SOURCE, "-c:v", "libopenh264", "-b:v", "2M", "-pix_fmt", "yuv420p", str(self.out)])
            self.assertGreater(self.out.stat().st_size, 0)
            self.out.unlink()

    def test_everything_else_is_started_as_it_was_written(self):
        said = subprocess.run([sys.executable, "-c", "import sys, json; print(json.dumps(sys.argv[1:]))", "libopenh264"], capture_output=True, text=True, check=True)
        self.assertEqual(json.loads(said.stdout), ["libopenh264"])
        with self.assertRaises(subprocess.CalledProcessError):
            subprocess.run([FFMPEG, *SOURCE, "-c:v", "libx264", str(self.out)], check=True, capture_output=True)

    def test_twice_is_once(self):
        first = subprocess.Popen.__init__
        util.keep_old_encoder()
        self.assertIs(subprocess.Popen.__init__, first)
