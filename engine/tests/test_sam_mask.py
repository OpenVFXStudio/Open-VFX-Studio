"""Following a thing through a clip (SAM 2): the clip's frames are not kept on the graphics card."""

import importlib.util
import types
import unittest
from unittest import mock

import numpy as np

from ovs_engine.runners import sam_mask


class Pixels(str):
    def to(self, dtype):
        return f"{self} as {dtype}"


class Processor:
    """The parts of the video processor used: which pictures it made ready, and how the session was asked for."""

    def __init__(self):
        self.ready, self.asked = [], None

    def video_processor(self, videos, device, return_tensors):  # noqa: ARG002 - as the real one is called
        self.ready += videos
        return types.SimpleNamespace(pixel_values_videos=[[Pixels(f"{v}@{device}") for v in videos]])

    def init_video_session(self, **kw):
        self.asked = kw
        return types.SimpleNamespace()


class FramesOffTheCard(unittest.TestCase):
    def test_a_frame_is_made_ready_when_it_is_asked_for(self):
        proc = Processor()
        s = sam_mask.session_of(proc, [f"p{i}" for i in range(20)], (64, 48), "cuda", "half")
        self.assertEqual(proc.ready, [])
        self.assertEqual(len(s.processed_frames), 20)
        self.assertEqual(s.processed_frames[7], "p7@cuda as half")
        self.assertEqual(proc.ready, ["p7"])
        self.assertEqual((s.video_width, s.video_height), (64, 48))
        # What is found on each frame grows with the clip too.
        self.assertEqual(proc.asked, {"inference_device": "cuda", "inference_state_device": "cpu", "dtype": "half"})


@unittest.skipUnless(importlib.util.find_spec("torch"), "needs torch")
class FollowingOnAMac(unittest.TestCase):
    """SAM 2 looks back at more and more frames, up to 16: a new size each time, and a Mac's PyTorch keeps the working
    memory of every size it met (24.6 GB on an M1 Pro, 5.0 GB in pieces)."""

    def split_on(self, where: str) -> bool:
        import torch.nn.functional as F

        real = F.scaled_dot_product_attention
        with mock.patch.object(sam_mask, "device", return_value=where), sam_mask.looking_back():
            return F.scaled_dot_product_attention is not real

    def test_it_looks_back_in_pieces_on_a_mac_only(self):
        self.assertEqual([self.split_on(w) for w in ("mps", "cuda", "cpu")], [True, False, False])


class LongShots(unittest.TestCase):
    """A shot longer than one go: each next go starts where the thing was seen last."""

    def follow(self, first, end, at, seen=lambda i: True, long=10):
        self.goes = []

        def run(a, b, on, hint):
            self.goes.append((a, b, on, hint))
            self.assertLessEqual(b - a, long)
            self.assertTrue(a <= on < b)
            masks = {}
            for i in range(a, b):
                masks[i] = np.zeros((4, 200), dtype=bool)
                if seen(i):
                    masks[i][1:3, i : i + 2] = True
            return masks

        return sam_mask.in_goes(run, first, end, at, "asked", long)

    def test_a_short_one_is_one_go(self):
        self.assertEqual(sorted(self.follow(3, 12, 5)), list(range(3, 12)))
        self.assertEqual(self.goes, [(3, 12, 5, "asked")])

    def test_a_long_one_goes_on_both_ways(self):
        masks = self.follow(2, 41, 20)
        self.assertEqual(sorted(masks), list(range(2, 41)))
        self.assertTrue(all(masks[i][1, i] for i in masks))
        self.assertEqual(self.goes[0], (15, 25, 20, "asked"))
        self.assertEqual(self.goes[1], (24, 34, 24, ([24.0, 1.0, 26.0, 3.0], None, None)))
        self.assertEqual(self.goes[3], (6, 16, 15, ([15.0, 1.0, 17.0, 3.0], None, None)))

    def test_it_goes_on_from_where_it_was_seen_and_ends_when_it_is_gone(self):
        masks = self.follow(0, 40, 0, seen=lambda i: i < 8 or i >= 15)
        self.assertEqual(self.goes[1][:3], (7, 17, 7))
        self.assertEqual(sorted(masks), list(range(40)))
        gone = self.follow(0, 40, 0, seen=lambda i: i < 1)
        self.assertEqual(sorted(gone), list(range(10)))


if __name__ == "__main__":
    unittest.main()
