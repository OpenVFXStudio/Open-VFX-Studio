"""Following a thing through a clip (SAM 2): the clip's frames stay off the graphics card."""

import types
import unittest

from ovs_engine.runners import sam_mask


class Session:
    def __init__(self, **kw):
        self.kw, self.frames = kw, []

    def add_new_frame(self, pixels, frame_idx=None):
        self.frames.append((frame_idx, pixels))


class Processor:
    """The parts of the video processor used: how many pictures it was given at once, and the session's devices."""

    def __init__(self):
        self.at_once, self.session = [], None

    def video_processor(self, videos, device, return_tensors):  # noqa: ARG002 - as the real one is called
        self.at_once.append(len(videos))
        return types.SimpleNamespace(pixel_values_videos=[[f"{v}@{device}" for v in videos]])

    def init_video_session(self, **kw):
        self.session = Session(**kw)
        return self.session


class FramesOffTheCard(unittest.TestCase):
    def test_frames_are_made_ready_a_few_at_a_time_and_kept_in_memory(self):
        proc = Processor()
        images = [f"p{i}" for i in range(20)]
        s = sam_mask.session_of(proc, images, (64, 48), "cuda", "half")
        self.assertEqual(sum(proc.at_once), 20)
        self.assertLessEqual(max(proc.at_once), 8)
        self.assertEqual(s.frames, [(i, f"p{i}@cuda") for i in range(20)])
        self.assertEqual((s.video_width, s.video_height), (64, 48))
        self.assertEqual((s.kw["inference_device"], s.kw["dtype"]), ("cuda", "half"))
        # What grows with the clip's length: its frames, and what was found on each.
        self.assertEqual((s.kw["video_storage_device"], s.kw["inference_state_device"]), ("cpu", "cpu"))
        self.assertNotIn("video", s.kw)


if __name__ == "__main__":
    unittest.main()
