"""Object removal: how far a mask grows before the masked part is painted."""

import unittest
from unittest import mock

import numpy as np
from PIL import Image, ImageFilter

from ovs_engine.runners import inpaint


def masks():
    """An empty one, one in the middle, one in a corner, two parts far apart, soft edges."""
    for boxes in ([], [(30, 20, 40, 30)], [(0, 0, 5, 4), (118, 76, 120, 80)], [(10, 10, 12, 60), (100, 5, 110, 9)]):
        m = np.zeros((80, 120), dtype=np.uint8)
        for k, (a, b, c, d) in enumerate(boxes):
            m[b:d, a:c] = 255 - 90 * k
        yield Image.fromarray(m)


class GrownMask(unittest.TestCase):
    def test_it_grows_as_far_everywhere(self):
        for m in masks():
            for by in (0, 1, 8):
                want = m.filter(ImageFilter.MaxFilter(2 * by + 1)) if by else m
                self.assertEqual(inpaint.grown(m, by).tobytes(), want.tobytes(), (m.getbbox(), by))

    def test_only_the_masked_part_is_worked_on(self):
        # On a whole 1080p frame it took a second, more than the painting.
        m = Image.new("L", (1920, 1080), 0)
        m.paste(255, (900, 500, 1000, 560))
        seen = []
        real = ImageFilter.MaxFilter.filter
        with mock.patch.object(ImageFilter.MaxFilter, "filter", lambda f, im: seen.append(im.size) or real(f, im)):
            inpaint.grown(m, 8)
        self.assertEqual(seen, [(116, 76)])


class Painted(unittest.TestCase):
    def test_what_is_not_masked_stays_as_it_was(self):
        # The network draws the whole picture anew: a corner far from the thing turned white in a finished video.
        import torch

        rng = np.random.default_rng(1)
        was = rng.integers(0, 256, (77, 121, 3), dtype=np.uint8)
        mask = Image.new("L", (121, 77), 0)
        mask.paste(255, (40, 30, 60, 50))
        with mock.patch.object(inpaint, "device", lambda: "cpu"):
            now = np.asarray(inpaint.paint(lambda x, m: torch.ones_like(x), Image.fromarray(was), mask, 4))
        gone = np.zeros((77, 121), dtype=bool)
        gone[26:54, 36:64] = True
        self.assertTrue((now[gone] == 255).all())
        self.assertTrue((now[~gone] == was[~gone]).all())


if __name__ == "__main__":
    unittest.main()
