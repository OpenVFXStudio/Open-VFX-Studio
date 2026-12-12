"""Pose data, COCO-17/WholeBody → OpenPose-18, the OpenPose renderer and DWPose's pre/post-processing (ovs_engine.pose).

Pure functions run for real; the detectors are fake callables and fake ONNX sessions: no weights, no GPU."""

from __future__ import annotations

import math
import unittest

import numpy as np
from PIL import Image

from ovs_engine import pose


def coco17(points: dict[int, tuple[float, float]], n: int = 17) -> tuple[list, list]:
    """A COCO keypoint list with `points` set (score 0.9) and every other joint at (0, 0) with score 0."""
    pts = [[0.0, 0.0] for _ in range(n)]
    scores = [0.0] * n
    for i, xy in points.items():
        pts[i] = list(xy)
        scores[i] = 0.9
    return pts, scores


class FakeInput:
    def __init__(self, name: str, shape: list) -> None:
        self.name, self.shape = name, shape


class FakeSession:
    """An onnxruntime.InferenceSession stand-in: records what it was fed, answers with `answer(feed)`."""

    def __init__(self, shape: list, answer) -> None:
        self.inputs = [FakeInput("input", shape)]
        self.answer = answer
        self.fed: list[np.ndarray] = []

    def get_inputs(self):
        return self.inputs

    def run(self, names, feed):
        assert names is None
        (x,) = feed.values()
        self.fed.append(x)
        return self.answer(x)


class OpenPose18(unittest.TestCase):
    def test_body_order_limbs_and_colours(self) -> None:
        self.assertEqual(
            pose.BODY,
            [
                "nose", "neck", "r_shoulder", "r_elbow", "r_wrist", "l_shoulder", "l_elbow", "l_wrist", "r_hip",
                "r_knee", "r_ankle", "l_hip", "l_knee", "l_ankle", "r_eye", "l_eye", "r_ear", "l_ear",
            ],
        )
        # controlnet_aux's limbSeq, 1-indexed there.
        one_indexed = [(2, 3), (2, 6), (3, 4), (4, 5), (6, 7), (7, 8), (2, 9), (9, 10), (10, 11), (2, 12), (12, 13),
                       (13, 14), (2, 1), (1, 15), (15, 17), (1, 16), (16, 18)]
        self.assertEqual(pose.LIMBS, [(a - 1, b - 1) for a, b in one_indexed])
        self.assertEqual(len(pose.COLORS), 18)
        self.assertEqual(pose.COLORS[0], (255, 0, 0))
        self.assertEqual(pose.COLORS[-1], (255, 0, 85))

    def test_coco17_maps_onto_openpose18_with_the_neck_between_the_shoulders(self) -> None:
        # COCO-17: 0 nose, 1 l_eye, 2 r_eye, 3 l_ear, 4 r_ear, 5 l_shoulder, 6 r_shoulder, ... 16 r_ankle
        pts = [[i / 100, i / 50] for i in range(17)]
        body = pose.from_coco17(pts, [0.9] * 17)
        self.assertEqual(len(body), 18)
        self.assertEqual(body[0], [0.0, 0.0])  # nose
        self.assertEqual(body[1], [0.055, 0.11])  # neck: midpoint of COCO 5 and 6
        self.assertEqual(body[2], [0.06, 0.12])  # r_shoulder ← COCO 6
        self.assertEqual(body[5], [0.05, 0.1])  # l_shoulder ← COCO 5
        self.assertEqual(body[4], [0.1, 0.2])  # r_wrist ← COCO 10
        self.assertEqual(body[10], [0.16, 0.32])  # r_ankle ← COCO 16
        self.assertEqual(body[13], [0.15, 0.3])  # l_ankle ← COCO 15
        self.assertEqual(body[14], [0.02, 0.04])  # r_eye ← COCO 2
        self.assertEqual(body[15], [0.01, 0.02])  # l_eye ← COCO 1
        self.assertEqual(body[16], [0.04, 0.08])  # r_ear ← COCO 4
        self.assertEqual(body[17], [0.03, 0.06])  # l_ear ← COCO 3

    def test_joints_under_the_threshold_are_missing_and_so_is_a_neck_without_both_shoulders(self) -> None:
        pts, scores = coco17({0: (0.5, 0.1), 5: (0.4, 0.3), 6: (0.6, 0.3)})
        scores[6] = 0.2
        body = pose.from_coco17(pts, scores, threshold=0.3)
        self.assertEqual(body[0], [0.5, 0.1])
        self.assertIsNone(body[2], "r_shoulder under the threshold")
        self.assertIsNone(body[1], "no neck without both shoulders")
        self.assertEqual(body[5], [0.4, 0.3])
        self.assertEqual(sum(j is None for j in body), 16)

    def test_wholebody_gives_body_hands_and_face(self) -> None:
        pts = [[0.5, 0.5]] * 133
        scores = [0.9] * 133
        scores[91] = 0.1  # the first left-hand point
        person = pose.from_wholebody(pts, scores)
        self.assertEqual(len(person["body"]), 18)
        self.assertEqual([len(h) for h in person["hands"]], [21, 21])
        self.assertIsNone(person["hands"][0][0])
        self.assertEqual(person["hands"][1][0], [0.5, 0.5])
        self.assertEqual(len(person["face"]), 68)

    def test_clean_clamps_drops_empty_people_and_refuses_bad_shapes(self) -> None:
        body = [None] * 18
        body[0] = [1.4, -0.2]
        p = pose.clean({"width": 640, "height": 480, "people": [{"body": body}, {"body": [None] * 18}]})
        self.assertEqual(p, {"width": 640, "height": 480, "people": [{"body": [[1.0, 0.0]] + [None] * 17}]})
        with self.assertRaisesRegex(ValueError, "18"):
            pose.clean({"width": 1, "height": 1, "people": [{"body": [None] * 17}]})
        with self.assertRaisesRegex(ValueError, "joint"):
            pose.clean({"width": 1, "height": 1, "people": [{"body": [["a", 0]] + [None] * 17}]})


class Render(unittest.TestCase):
    def test_draws_the_openpose_colours_at_the_joints_and_limbs(self) -> None:
        body = [None] * 18
        body[0] = [0.5, 0.2]  # nose
        body[1] = [0.5, 0.5]  # neck
        body[5] = [0.75, 0.5]  # l_shoulder
        img = pose.render({"width": 512, "height": 512, "people": [{"body": body}]}, 512, 512)
        self.assertEqual(img.size, (512, 512))
        self.assertEqual(img.mode, "RGB")
        self.assertEqual(img.getpixel((256, 102)), (255, 0, 0), "the nose: colour 0")
        self.assertEqual(img.getpixel((256, 256)), (255, 85, 0), "the neck: colour 1")
        self.assertEqual(img.getpixel((384, 256)), (85, 255, 0), "the left shoulder: colour 5")
        # limb 12 (neck → nose) is colour 12 × 0.6; limb 1 (neck → l_shoulder) colour 1 × 0.6
        self.assertEqual(img.getpixel((256, 180)), (0, 0, 153))
        self.assertEqual(img.getpixel((320, 256)), (153, 51, 0))
        self.assertEqual(img.getpixel((10, 10)), (0, 0, 0), "black canvas")

    def test_missing_joints_draw_nothing(self) -> None:
        body = [None] * 18
        body[1] = [0.5, 0.5]
        img = pose.render({"width": 100, "height": 100, "people": [{"body": body}]}, 256, 256)
        arr = np.asarray(img)
        lit = np.argwhere(arr.sum(axis=2) > 0)
        # only the neck's dot: nothing far from (128, 128)
        self.assertTrue(len(lit) > 0)
        self.assertLessEqual(np.abs(lit - [128, 128]).max(), 3)

    def test_stick_and_dots_scale_with_the_picture(self) -> None:
        body = [None] * 18
        body[1] = [0.5, 0.5]
        small = np.asarray(pose.render({"width": 1, "height": 1, "people": [{"body": body}]}, 512, 512))
        big = np.asarray(pose.render({"width": 1, "height": 1, "people": [{"body": body}]}, 1024, 1024))
        self.assertAlmostEqual((big.sum(axis=2) > 0).sum() / (small.sum(axis=2) > 0).sum(), 4, delta=0.8)

    def test_hands_and_face(self) -> None:
        hand = [[0.2 + 0.01 * i, 0.2] for i in range(21)]
        face = [[0.6, 0.6]] + [None] * 67
        img = pose.render({"width": 1, "height": 1, "people": [{"body": [None] * 18, "hands": [hand, [None] * 21], "face": face}]}, 512, 512)
        self.assertEqual(img.getpixel((307, 307)), (255, 255, 255), "a face point is white")
        self.assertEqual(img.getpixel((102, 102)), (0, 0, 255), "a hand point")
        self.assertEqual(img.getpixel((300, 400)), (0, 0, 0))


class ViTPose(unittest.TestCase):
    def test_people_found_and_their_joints_become_a_pose(self) -> None:
        image = Image.new("RGB", (200, 100))
        seen = {}

        def find_people(img):
            seen["find"] = img.size
            return [[10.0, 20.0, 110.0, 90.0]]

        def keypoints_of(img, boxes):
            seen["boxes"] = boxes
            pts, scores = coco17({0: (100.0, 30.0), 5: (80.0, 50.0), 6: (120.0, 50.0)})
            return [(pts, scores)]

        p = pose.vitpose(image, find_people, keypoints_of)
        self.assertEqual(seen, {"find": (200, 100), "boxes": [[10.0, 20.0, 110.0, 90.0]]})
        self.assertEqual((p["width"], p["height"]), (200, 100))
        self.assertEqual(len(p["people"]), 1)
        body = p["people"][0]["body"]
        self.assertEqual(body[0], [0.5, 0.3])
        self.assertEqual(body[1], [0.5, 0.5])
        self.assertNotIn("hands", p["people"][0])

    def test_nobody_found_is_an_empty_pose(self) -> None:
        p = pose.vitpose(Image.new("RGB", (64, 48)), lambda img: [], lambda img, boxes: self.fail("no boxes, no call"))
        self.assertEqual(p, {"width": 64, "height": 48, "people": []})


class DWPosePre(unittest.TestCase):
    def test_box_to_centre_and_scale_with_the_input_aspect(self) -> None:
        center, scale = pose.box_to_cs([100, 0, 200, 100], padding=1.25)
        self.assertEqual(list(center), [150, 50])
        self.assertEqual(list(scale), [125, 125])
        fixed = pose.fix_aspect(scale, 288 / 384)
        self.assertAlmostEqual(fixed[0], 125)
        self.assertAlmostEqual(fixed[1], 125 / 0.75)

    def test_affine_crop_puts_the_box_centre_at_the_crop_centre(self) -> None:
        img = Image.new("RGB", (200, 100))
        img.paste((255, 0, 0), (146, 46, 154, 54))  # a red block around (150, 50)
        crop = pose.crop_affine(img, np.array([150.0, 50.0]), np.array([125.0, 125 / 0.75]), (288, 384))
        self.assertEqual(crop.size, (288, 384))
        r, g, b = crop.getpixel((144, 192))
        self.assertGreater(r, 200)
        self.assertLess(g, 40)
        self.assertEqual(crop.getpixel((5, 5)), (0, 0, 0), "outside the picture is black")

    def test_yolox_input_is_the_picture_scaled_into_640_padded_with_114(self) -> None:
        img = Image.new("RGB", (1280, 320), (255, 0, 0))
        x, ratio = pose.yolox_input(img)
        self.assertEqual(x.shape, (1, 3, 640, 640))
        self.assertEqual(x.dtype, np.float32)
        self.assertEqual(ratio, 0.5)
        self.assertEqual(list(x[0, :, 10, 10]), [0, 0, 255], "BGR, as YOLOX was trained")
        self.assertEqual(list(x[0, :, 200, 10]), [114, 114, 114], "padded below")


class DWPosePost(unittest.TestCase):
    def test_yolox_output_decodes_to_person_boxes_in_picture_pixels(self) -> None:
        out = np.zeros((1, 8400, 85), np.float32)
        i = 20 * 80 + 10  # stride-8 grid cell (10, 20)
        out[0, i, :4] = [0.5, 0.5, math.log(10), math.log(20)]  # centre (84, 164), size 80×160 at 640
        out[0, i, 4] = 0.9
        out[0, i, 5] = 0.9  # class 0: person
        j = i + 1  # a cat next to it
        out[0, j, :4] = [0.5, 0.5, math.log(10), math.log(20)]
        out[0, j, 4] = 0.9
        out[0, j, 6] = 0.9
        boxes = pose.yolox_boxes(out, ratio=0.5)
        self.assertEqual(len(boxes), 1)
        np.testing.assert_allclose(boxes[0], [88, 168, 248, 488], atol=1e-3)

    def test_overlapping_boxes_keep_the_best(self) -> None:
        boxes = np.array([[0, 0, 10, 10], [1, 1, 11, 11], [50, 50, 60, 60]], np.float32)
        keep = pose.nms(boxes, np.array([0.8, 0.9, 0.7]), 0.45)
        self.assertEqual(list(keep), [1, 2])

    def test_simcc_decode_maps_back_to_the_picture(self) -> None:
        sx = np.zeros((1, 2, 576), np.float32)
        sy = np.zeros((1, 2, 768), np.float32)
        sx[0, 0, 288] = 0.8
        sy[0, 0, 384] = 0.7
        sx[0, 1, 0] = 0.0  # nothing found for joint 1
        points, scores = pose.simcc_decode(sx, sy, split=2.0)
        self.assertEqual(points.shape, (2, 2))
        self.assertEqual(list(points[0]), [144, 192])
        self.assertAlmostEqual(float(scores[0]), 0.7, places=6, msg="the smaller of the two maxima")
        self.assertEqual(float(scores[1]), 0.0)
        back = pose.to_picture(points, (288, 384), np.array([150.0, 50.0]), np.array([125.0, 125 / 0.75]))
        np.testing.assert_allclose(back[0], [150, 50], atol=1e-4)

    def test_dwpose_with_fake_sessions(self) -> None:
        img = Image.new("RGB", (400, 200), (30, 30, 30))

        def detect(x):
            out = np.zeros((1, 8400, 85), np.float32)
            i = 20 * 80 + 10
            out[0, i, :4] = [0.5, 0.5, math.log(10), math.log(20)]
            out[0, i, 4:6] = 0.9
            return [out]

        def keypoints(x):
            n = x.shape[0]
            sx = np.zeros((n, 133, 576), np.float32)
            sy = np.zeros((n, 133, 768), np.float32)
            sx[:, :, 288] = 0.9  # every joint at the crop's centre
            sy[:, :, 384] = 0.9
            sx[:, 9, :] = 0.0  # COCO 9 (l_wrist) not found
            return [sx, sy]

        det = FakeSession([1, 3, 640, 640], detect)
        est = FakeSession([1, 3, 384, 288], keypoints)
        p = pose.dwpose(img, det, est)
        self.assertEqual(det.fed[0].shape, (1, 3, 640, 640))
        self.assertEqual(est.fed[0].shape, (1, 3, 384, 288))
        self.assertLess(abs(float(est.fed[0].mean())), 3, "normalised with the ImageNet mean and std")
        self.assertEqual((p["width"], p["height"]), (400, 200))
        self.assertEqual(len(p["people"]), 1)
        person = p["people"][0]
        # the box (at 640: 44..124 × 84..244, ratio 640/400 = 1.6) → centre (52.5, 102.5) in the picture
        self.assertAlmostEqual(person["body"][0][0], 52.5 / 400, places=3)
        self.assertAlmostEqual(person["body"][0][1], 102.5 / 200, places=3)
        self.assertIsNone(person["body"][7], "l_wrist (COCO 9) missing")
        self.assertEqual([len(h) for h in person["hands"]], [21, 21])
        self.assertEqual(len(person["face"]), 68)

    def test_dwpose_without_hands_or_face(self) -> None:
        img = Image.new("RGB", (64, 64))
        det = FakeSession([1, 3, 640, 640], lambda x: [np.zeros((1, 8400, 85), np.float32)])
        est = FakeSession([1, 3, 384, 288], lambda x: self.fail("nobody found, no pose run"))
        self.assertEqual(pose.dwpose(img, det, est, hands=False, face=False), {"width": 64, "height": 64, "people": []})


if __name__ == "__main__":
    unittest.main()
