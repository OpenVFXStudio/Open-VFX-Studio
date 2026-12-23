"""Control maps (ovs_engine.runners.controlmap, the depth runner's control kinds, addons fitting the map): canny, soft
edge, normal from depth and `fit` run for real; ViTPose, RT-DETR, DWPose and the depth model are fakes."""

from __future__ import annotations

import math
import shutil
import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock

import numpy as np
from PIL import Image

from ovs_engine import __main__ as main
from ovs_engine import runners
from ovs_engine.runners import controlmap, depth
from tests.test_pose import FakeSession


class Report:
    def __init__(self) -> None:
        self.progresses: list[float] = []
        self.messages: list[str] = []

    def progress(self, f: float) -> None:
        self.progresses.append(f)

    def message(self, text: str) -> None:
        self.messages.append(text)


def square(size: int = 64, lo: int = 16, hi: int = 48, value: int = 255) -> Image.Image:
    img = Image.new("RGB", (size, size))
    img.paste((value, value, value), (lo, lo, hi, hi))
    return img


def colours(img: Image.Image) -> set:
    return {tuple(int(v) for v in c) for c in np.asarray(img.convert("RGB")).reshape(-1, 3)}


def edge_count(img: Image.Image) -> int:
    return int((np.asarray(img.convert("L")) > 0).sum())


class Canny(unittest.TestCase):
    def test_a_white_square_on_black_gives_its_outline(self) -> None:
        out = controlmap.canny(square(), 100, 200)
        self.assertEqual(out.size, (64, 64))
        self.assertEqual(out.mode, "RGB")
        a = np.asarray(out.convert("L"))
        self.assertTrue(set(np.unique(a)) <= {0, 255}, "edges are white on black")
        ys, xs = np.nonzero(a)
        self.assertGreater(len(ys), 4 * 25, "all four sides")
        # every edge pixel is on the square's border (within a pixel), none inside or far outside
        near = (np.minimum(np.abs(ys - 15.5), np.abs(ys - 47.5)) <= 1) | (np.minimum(np.abs(xs - 15.5), np.abs(xs - 47.5)) <= 1)
        self.assertTrue(near.all())
        self.assertEqual(a[32, 32], 0)
        self.assertEqual(a[2, 2], 0)
        for side in (a[16:48, 14:18], a[16:48, 46:50], a[14:18, 16:48], a[46:50, 16:48]):
            self.assertTrue((side.max(axis=0 if side.shape[0] < side.shape[1] else 1) > 0).all(), "a closed outline")

    def test_thresholds_change_how_much_is_found(self) -> None:
        img = square(96, 8, 40)
        img.paste((30, 30, 30), (56, 56, 88, 88))  # a faint square
        strict = edge_count(controlmap.canny(img, 100, 200))
        loose = edge_count(controlmap.canny(img, 20, 40))
        self.assertGreater(loose, strict)
        self.assertEqual(np.asarray(controlmap.canny(img, 100, 200).convert("L"))[56:88, 50:94].max(), 0, "the faint one is gone at 100/200")

    def test_weak_edges_connected_to_strong_ones_are_kept(self) -> None:
        img = Image.new("L", (64, 64))
        img.paste(255, (16, 16, 32, 48))  # a bright left half …
        img.paste(40, (32, 16, 48, 48))  # … and a dim right half
        a = np.asarray(controlmap.canny(img.convert("RGB"), 100, 200).convert("L"))
        self.assertGreater(a[16:48, 46:50].sum(), 0, "the dim right side hangs on the bright outline")


class Hysteresis(unittest.TestCase):
    def long_weak_chain(self, size: int = 1024) -> Image.Image:
        """A bright square (strong edges) with a dim bar running off it across the picture (a ~970 px weak edge)."""
        img = Image.new("L", (size, size))
        img.paste(40, (40, 200, size - 10, 260))  # dim: its edges are weak at 100/200
        img.paste(255, (20, 180, 60, 280))  # bright, touching the bar
        return img.convert("RGB")

    def test_a_long_weak_edge_hanging_on_a_strong_one_is_kept(self) -> None:
        a = np.asarray(controlmap.canny(self.long_weak_chain(), 100, 200).convert("L"))
        self.assertGreater(a[198:202, 900:1000].sum(), 0, "the far end of the bar's top edge")
        self.assertGreater(a[200:260, 1012:1016].sum(), 0, "and its end")

    def test_hysteresis_cost_follows_the_weak_pixels_not_the_chain_length(self) -> None:
        import time

        # A guard for slow machines: a fixed amount of numpy work first.
        t = time.perf_counter()
        for _ in range(20):
            np.sort(np.random.default_rng(0).random(200_000))
        if time.perf_counter() - t > 1.0:
            self.skipTest("this machine is too slow for the timing check")
        img = self.long_weak_chain()
        controlmap.canny(Image.new("RGB", (64, 64)))  # warm up
        t = time.perf_counter()
        controlmap.canny(img, 100, 200)
        self.assertLess(time.perf_counter() - t, 0.5)

    def test_components_without_a_strong_pixel_go(self) -> None:
        weak = np.zeros((6, 12), bool)
        strong = np.zeros((6, 12), bool)
        weak[1, 1:5] = True  # a chain with a strong pixel at its end
        strong[1, 4] = True
        weak[2, 5] = True  # diagonal neighbour: 8-connected
        weak[4, 8:11] = True  # a chain with none
        kept = controlmap.hysteresis(weak, strong)
        expected = np.zeros((6, 12), bool)
        expected[1, 1:5] = True
        expected[2, 5] = True
        np.testing.assert_array_equal(kept, expected)
        self.assertFalse(controlmap.hysteresis(np.zeros((3, 3), bool), np.zeros((3, 3), bool)).any())


class SoftEdge(unittest.TestCase):
    def picture(self) -> Image.Image:
        img = Image.new("RGB", (96, 96), (40, 40, 40))
        img.paste((200, 200, 200), (20, 20, 70, 70))
        img.paste((120, 90, 60), (40, 50, 90, 80))
        return img

    def test_strength_changes_the_result(self) -> None:
        weak = np.asarray(controlmap.softedge(self.picture(), 0.1).convert("L"), np.float64)
        strong = np.asarray(controlmap.softedge(self.picture(), 0.9).convert("L"), np.float64)
        self.assertGreater(strong.sum(), weak.sum())
        self.assertGreater(weak.sum(), 0)

    def test_lines_are_light_on_black_and_soft(self) -> None:
        out = controlmap.softedge(self.picture(), 0.5)
        self.assertEqual((out.size, out.mode), ((96, 96), "RGB"))
        a = np.asarray(out.convert("L"))
        self.assertEqual(a[5, 5], 0, "a flat area has no line")
        self.assertGreater(len(np.unique(a)), 3, "soft: more than two levels")

    def test_a_flat_picture_has_no_lines(self) -> None:
        self.assertEqual(np.asarray(controlmap.softedge(Image.new("RGB", (32, 32), (90, 90, 90)), 1.0)).max(), 0)


class Normal(unittest.TestCase):
    def test_a_plane_facing_the_camera_is_flat_blue(self) -> None:
        n = controlmap.normal_from_depth(Image.new("L", (32, 24), 180))
        self.assertEqual((n.size, n.mode), ((32, 24), "RGB"))
        self.assertEqual(colours(n), {(128, 128, 255)})

    def test_a_slope_leans_the_normal(self) -> None:
        ramp = np.tile(np.linspace(60, 250, 64), (32, 1)).astype(np.uint8)
        n = np.asarray(controlmap.normal_from_depth(Image.fromarray(ramp, "L")))
        mid = n[16, 32]
        self.assertNotEqual(int(mid[0]), 128)
        self.assertEqual(int(mid[1]), 128, "no slope up/down")
        self.assertLess(int(mid[2]), 255)


    def test_float_depth_gives_a_steady_slope_without_bands(self) -> None:
        # a floor whose depth rises slowly downwards: in 8 bits it steps every few rows, in float it does not
        ramp = np.repeat(np.linspace(120, 255, 540, dtype=np.float32)[:, None], 960, 1)
        g = np.asarray(controlmap.normal_from_depth(ramp))[100:440, 480, 1].astype(int)
        self.assertLessEqual(g.max() - g.min(), 1, "one steady green")
        self.assertGreater(g.mean(), 140)


class Fit(unittest.TestCase):
    def test_a_4_3_map_in_a_16_9_generation_is_letterboxed_not_stretched(self) -> None:
        out = controlmap.fit(Image.new("RGB", (400, 300), (255, 255, 255)), 640, 360)
        self.assertEqual(out.size, (640, 360))
        a = np.asarray(out.convert("L"))
        cols = np.nonzero(a[180] > 128)[0]
        self.assertEqual((cols.min(), cols.max()), (80, 559), "480 wide (360 × 4/3), centred")
        self.assertEqual(a[:, :78].max(), 0)
        self.assertEqual(a[:, 562:].max(), 0)
        self.assertTrue((a[:, 82:558] > 250).all(), "full height")

    def test_a_tall_map_gets_bars_above_and_below(self) -> None:
        out = controlmap.fit(Image.new("RGB", (300, 300), (255, 255, 255)), 200, 400)
        a = np.asarray(out.convert("L"))
        rows = np.nonzero(a[:, 100] > 128)[0]
        self.assertEqual((rows.min(), rows.max()), (100, 299))

    def test_the_same_size_is_left_as_is(self) -> None:
        img = square()
        out = controlmap.fit(img, 64, 64)
        np.testing.assert_array_equal(np.asarray(out), np.asarray(img))

    def test_a_fill_colour_for_the_bars(self) -> None:
        out = controlmap.fit(Image.new("RGB", (400, 300), (128, 128, 255)), 640, 360, fill=(128, 128, 255))
        self.assertEqual(colours(out), {(128, 128, 255)})

    def test_keeps_the_pose_proportions(self) -> None:
        # a circle stays a circle: its width and height in the fitted map are equal
        img = Image.new("RGB", (400, 300))
        from PIL import ImageDraw

        ImageDraw.Draw(img).ellipse((150, 100, 250, 200), fill=(255, 0, 0))
        a = np.asarray(controlmap.fit(img, 1024, 576))[..., 0] > 128
        ys, xs = np.nonzero(a)
        self.assertAlmostEqual((xs.max() - xs.min()) / (ys.max() - ys.min()), 1.0, delta=0.03)


class Runners(unittest.TestCase):
    def setUp(self) -> None:
        self.dir = Path(tempfile.mkdtemp(prefix="ovs 제어 맵 "))
        self.out = self.dir / "출력 폴더"
        self.out.mkdir()
        self.ref = self.dir / "참고 그림 1.png"
        square(64).resize((80, 60)).save(self.ref)

    def tearDown(self) -> None:
        shutil.rmtree(self.dir, ignore_errors=True)

    def control(self) -> Image.Image:
        with Image.open(self.out / "control.png") as img:
            img.load()
            return img

    def test_runner_ids_are_registered(self) -> None:
        for rid in ("pose", "pose-dw", "controlmap", "depth"):
            r = runners.load(rid)
            self.assertTrue(callable(r.generate) and callable(r.smoke), rid)
        self.assertIsNot(runners.load("pose"), runners.load("pose-dw"))

    def test_edges_at_the_references_size(self) -> None:
        res = runners.load("controlmap").generate({}, {"kind": "edges", "image": str(self.ref), "settings": {"low": 100, "high": 200}}, self.out, Report())
        self.assertEqual(res, {"kind": "image", "files": ["control.png"]})
        self.assertEqual(self.control().size, (80, 60))
        self.assertGreater(edge_count(self.control()), 0)

    def test_edges_default_thresholds_and_their_order(self) -> None:
        with mock.patch.object(controlmap, "canny", wraps=controlmap.canny) as c:
            runners.load("controlmap").generate({}, {"kind": "edges", "image": str(self.ref), "settings": {}}, self.out, Report())
            runners.load("controlmap").generate({}, {"kind": "edges", "image": str(self.ref), "settings": {"low": 300, "high": 50}}, self.out, Report())
        self.assertEqual([call.args[1:] for call in c.call_args_list], [(100, 200), (50, 255)])

    def test_softedge(self) -> None:
        res = runners.load("controlmap").generate({}, {"kind": "softedge", "image": str(self.ref), "settings": {"strength": 0.7}}, self.out, Report())
        self.assertEqual(res["files"], ["control.png"])
        self.assertEqual(self.control().size, (80, 60))

    def test_pose_rerender_from_given_joints_needs_no_model(self) -> None:
        body = [None] * 18
        body[1] = [0.5, 0.5]
        body[0] = [1.3, 0.1]  # dragged off the picture: clamped
        given = {"width": 80, "height": 60, "people": [{"body": body}]}
        with mock.patch.object(controlmap, "_load_vitpose", side_effect=AssertionError("no model")), mock.patch.object(
            controlmap, "_load_dwpose", side_effect=AssertionError("no model")
        ):
            res = runners.load("controlmap").generate({}, {"kind": "pose", "pose": given, "settings": {}}, self.out, Report())
        self.assertEqual(res["kind"], "image")
        self.assertEqual(res["files"], ["control.png"])
        self.assertEqual(res["pose"]["people"][0]["body"][0], [1.0, 0.1])
        self.assertEqual(self.control().size, (80, 60))
        self.assertEqual(self.control().getpixel((40, 30)), (255, 85, 0), "the neck")

    def test_pose_rerender_takes_a_given_size(self) -> None:
        given = {"width": 80, "height": 60, "people": []}
        runners.load("controlmap").generate({}, {"kind": "pose", "pose": given, "width": 160, "height": 120}, self.out, Report())
        self.assertEqual(self.control().size, (160, 120))

    def test_pose_rerender_size_is_bounded(self) -> None:
        given = {"width": 80, "height": 60, "people": []}
        for w, h in ((0, 60), (-5, 60), (80, 8193), (100_000, 100_000)):
            with self.assertRaisesRegex(RuntimeError, "8192"):
                runners.load("controlmap").generate({}, {"kind": "pose", "pose": given, "width": w, "height": h}, self.out, Report())
        runners.load("controlmap").generate({}, {"kind": "pose", "pose": given, "width": 8192, "height": 1}, self.out, Report())

    def test_unknown_kind_is_refused(self) -> None:
        with self.assertRaisesRegex(RuntimeError, "depth"):
            runners.load("controlmap").generate({}, {"kind": "depth", "image": str(self.ref)}, self.out, Report())

    def test_vitpose_runner_with_fake_models(self) -> None:
        def find_people(img):
            return [[0.0, 0.0, 80.0, 60.0]]

        def keypoints_of(img, boxes):
            pts = [[0.0, 0.0]] * 17
            scores = [0.0] * 17
            pts = list(pts)
            pts[0], scores[0] = [40.0, 15.0], 0.95
            return [(pts, scores)]

        with mock.patch.object(controlmap, "_load_vitpose", return_value=(find_people, keypoints_of)) as load:
            res = runners.load("pose").generate(
                {"repo": "usyd-community/vitpose-base-simple", "revision": "a" * 40, "remoteCode": False},
                {"kind": "pose", "image": str(self.ref), "settings": {}},
                self.out,
                Report(),
            )
        load.assert_called_once()
        self.assertEqual(res["files"], ["control.png"])
        self.assertEqual(res["pose"]["width"], 80)
        self.assertEqual(res["pose"]["people"][0]["body"][0], [0.5, 0.25])
        self.assertEqual(self.control().getpixel((40, 15)), (255, 0, 0))

    def test_detected_joints_off_the_picture_are_clamped_or_dropped(self) -> None:
        def keypoints_of(img, boxes):
            pts, scores = [[0.0, 0.0]] * 17, [0.0] * 17
            pts, scores = list(pts), list(scores)
            pts[0], scores[0] = [80.8, 15.0], 0.9  # 1 % past the right edge: onto it
            pts[9], scores[9] = [-20.0, 30.0], 0.9  # l_wrist well off the left: dropped
            return [(pts, scores)]

        with mock.patch.object(controlmap, "_load_vitpose", return_value=(lambda img: [[0, 0, 80, 60]], keypoints_of)):
            res = runners.load("pose").generate({"repo": "v", "revision": "a" * 40}, {"kind": "pose", "image": str(self.ref)}, self.out, Report())
        body = res["pose"]["people"][0]["body"]
        self.assertEqual(body[0], [1.0, 0.25])
        self.assertIsNone(body[7])

    def test_a_pose_detector_run_as_a_generator_says_what_to_use(self) -> None:
        # Final review I1: the core refuses it, but a run that still gets here (a recipe's `source` input, no `image`)
        # says what to do instead of failing with KeyError 'image', and loads no model.
        for rid in ("pose", "pose-dw"):
            with mock.patch.object(controlmap, "_load_vitpose") as vit, mock.patch.object(controlmap, "_load_dwpose") as dw:
                with self.assertRaisesRegex(RuntimeError, "make_control_map"):
                    runners.load(rid).generate({"repo": "x", "revision": "y"}, {"source": {"path": str(self.ref)}, "atSec": 0}, self.out, Report())
                vit.assert_not_called()
                dw.assert_not_called()

    def test_dwpose_needs_a_pinned_revision(self) -> None:
        with self.assertRaisesRegex(RuntimeError, "pinned"):
            controlmap._load_dwpose({"repo": "yzd-v/DWPose", "revision": None})

    def test_dwpose_runner_with_fake_sessions(self) -> None:
        def detect(x):
            out = np.zeros((1, 8400, 85), np.float32)
            out[0, 0, :4] = [0.5, 0.5, math.log(4), math.log(4)]
            out[0, 0, 4:6] = 0.9
            return [out]

        def keypoints(x):
            sx = np.zeros((1, 133, 576), np.float32)
            sy = np.zeros((1, 133, 768), np.float32)
            sx[:, :, 288] = sy[:, :, 384] = 0.9
            return [sx, sy]

        sessions = (FakeSession([1, 3, 640, 640], detect), FakeSession([1, 3, 384, 288], keypoints))
        with mock.patch.object(controlmap, "_load_dwpose", return_value=sessions):
            res = runners.load("pose-dw").generate(
                {"repo": "yzd-v/DWPose", "revision": "b" * 40, "remoteCode": False},
                {"kind": "pose", "image": str(self.ref), "settings": {"hands": False, "face": True}},
                self.out,
                Report(),
            )
        person = res["pose"]["people"][0]
        self.assertNotIn("hands", person)
        self.assertEqual(len(person["face"]), 68)
        self.assertEqual(self.control().size, (80, 60))

    def test_depth_runner_makes_depth_and_normal_control_maps(self) -> None:
        def fake_pipe(img):
            return {"depth": Image.new("L", img.size, 200), "predicted_depth": np.full((1, 30, 40), 3.5, np.float32)}

        with mock.patch.object(depth, "_load", return_value=fake_pipe):
            res = depth.generate({"repo": "depth-anything/Depth-Anything-V2-Small-hf"}, {"kind": "depth", "image": str(self.ref)}, self.out, Report())
            self.assertEqual(res, {"kind": "image", "files": ["control.png"]})
            self.assertEqual((self.control().size, self.control().mode), ((80, 60), "RGB"))
            self.assertEqual(self.control().getpixel((3, 3)), (200, 200, 200))
            res = depth.generate({"repo": "depth-anything/Depth-Anything-V2-Small-hf"}, {"kind": "normal", "image": str(self.ref)}, self.out, Report())
            self.assertEqual(res, {"kind": "image", "files": ["control.png"]})
            self.assertEqual(colours(self.control()), {(128, 128, 255)})

    def test_the_normal_map_comes_from_the_float_depth(self) -> None:
        ramp = Image.new("RGB", (240, 300))
        ramp.save(self.ref)
        floats = np.repeat(np.linspace(1.0, 4.0, 150, dtype=np.float32)[:, None], 120, 1)[None]  # half size, float

        def fake_pipe(img):
            eight = np.floor(np.repeat(np.linspace(120, 255, 300)[:, None], 240, 1)).astype(np.uint8)
            return {"depth": Image.fromarray(eight, "L"), "predicted_depth": floats}

        with mock.patch.object(depth, "_load", return_value=fake_pipe):
            depth.generate({"repo": "d"}, {"kind": "normal", "image": str(self.ref)}, self.out, Report())
        n = np.asarray(self.control())
        self.assertEqual(n.shape, (300, 240, 3))
        g = n[60:240, 120, 1].astype(int)
        self.assertLessEqual(g.max() - g.min(), 1, "no bands")
        self.assertGreater(g.mean(), 140)

    def test_the_depth_model_loads_safetensors_only(self) -> None:
        made = mock.Mock(return_value="PIPE")
        fake = types.ModuleType("transformers")
        fake.pipeline = made
        with mock.patch.dict(sys.modules, {"transformers": fake}), mock.patch.object(depth, "device", return_value="cuda"):
            self.assertEqual(depth._load({"repo": "depth-anything/Depth-Anything-V2-Small-hf", "revision": "e" * 40}), "PIPE")
        kwargs = made.call_args.kwargs
        self.assertEqual(kwargs["model_kwargs"], {"use_safetensors": True})
        self.assertEqual(kwargs["revision"], "e" * 40)

    def test_depth_runner_keeps_its_old_source_input(self) -> None:
        with mock.patch.object(depth, "_load", return_value=lambda img: {"depth": Image.new("L", img.size, 9)}):
            res = depth.generate({"repo": "x"}, {"source": {"path": str(self.ref)}}, self.out, Report())
        self.assertEqual(res, {"kind": "image", "files": ["depth.png"]})


class Jobs(unittest.TestCase):
    def test_the_model_carries_the_recipes_other_repositories(self) -> None:
        m = main._model({"repo": "usyd-community/vitpose-base-simple", "revision": "a" * 40, "modelFiles": {"PekingU/rtdetr_r50vd": "c" * 40}})
        self.assertEqual(m["files"], {"PekingU/rtdetr_r50vd": "c" * 40})
        self.assertEqual(main._model({"runner": "controlmap"}), {"repo": None, "revision": None, "remoteCode": False, "files": {}, "recipe": None, "adapter": None})

    def test_the_vitpose_detector_comes_from_the_jobs_files_at_its_pin(self) -> None:
        model = {
            "repo": "usyd-community/vitpose-base-simple",
            "revision": "a" * 40,
            "remoteCode": False,
            "files": {"usyd-community/vitpose-base-simple": "a" * 40, "PekingU/rtdetr_r50vd": "c" * 40},
        }
        self.assertEqual(controlmap.detector_repo(model), ("PekingU/rtdetr_r50vd", "c" * 40))
        with self.assertRaisesRegex(RuntimeError, "person detector"):
            controlmap.detector_repo({**model, "files": {}})


if __name__ == "__main__":
    unittest.main()
