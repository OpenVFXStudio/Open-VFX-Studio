"""Following a thing through a clip (SAM 2): the clip's frames are not kept on the graphics card."""

import types
import unittest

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


if __name__ == "__main__":
    unittest.main()
