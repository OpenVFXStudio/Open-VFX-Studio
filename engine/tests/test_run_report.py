"""The engine reports what it ran: the variants it loaded and the versions it ran on (the recipe card's source)."""

from __future__ import annotations

import contextlib
import importlib.metadata
import io
import json
import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock

from ovs_engine import __main__ as engine_main
from ovs_engine import runners


def fake_version(installed: dict):
    def version(name: str) -> str:
        if name in installed:
            return installed[name]
        raise importlib.metadata.PackageNotFoundError(name)

    return version


class VersionsTest(unittest.TestCase):
    def setUp(self) -> None:
        runners._VERSIONS = None
        self.addCleanup(setattr, runners, "_VERSIONS", None)

    def test_the_installed_packages_and_python_are_reported(self) -> None:
        torch = types.SimpleNamespace(version=types.SimpleNamespace(cuda="12.8"))
        with mock.patch.dict(sys.modules, {"torch": torch}), mock.patch.object(
            importlib.metadata, "version", fake_version({"torch": "2.9.0", "diffusers": "0.43.1", "transformers": "4.57.0"})
        ):
            v = runners.engine_versions()
        self.assertEqual(
            v,
            {
                "python": sys.version.split()[0],
                "torch": "2.9.0",
                "diffusers": "0.43.1",
                "transformers": "4.57.0",
                "cuda": "12.8",
            },
        )

    def test_a_package_that_is_not_installed_is_left_out_and_cpu_torch_has_no_cuda(self) -> None:
        torch = types.SimpleNamespace(version=types.SimpleNamespace(cuda=None))
        with mock.patch.dict(sys.modules, {"torch": torch}), mock.patch.object(
            importlib.metadata, "version", fake_version({"torch": "2.9.0+cpu"})
        ):
            v = runners.engine_versions()
        self.assertEqual(set(v), {"python", "torch"})

    def test_cuda_is_inferred_from_the_wheel_suffix_without_importing_torch(self) -> None:
        with mock.patch.dict(sys.modules), mock.patch.object(
            importlib.metadata, "version", fake_version({"torch": "2.9.0+cu128"})
        ), mock.patch.object(importlib, "import_module", side_effect=AssertionError("torch must not be imported")):
            sys.modules.pop("torch", None)
            v = runners.engine_versions()
        self.assertEqual(v["cuda"], "12.8")

    def test_a_cpu_wheel_without_torch_loaded_has_no_cuda(self) -> None:
        with mock.patch.dict(sys.modules), mock.patch.object(
            importlib.metadata, "version", fake_version({"torch": "2.9.0+cpu"})
        ):
            sys.modules.pop("torch", None)
            self.assertNotIn("cuda", runners.engine_versions())

    def test_the_versions_are_read_once_per_process(self) -> None:
        with mock.patch.object(importlib.metadata, "version", mock.Mock(side_effect=fake_version({}))) as read:
            runners.engine_versions()
            runners.engine_versions()
        self.assertEqual(read.call_count, 3)  # torch, diffusers, transformers: once


class RunnerResultTest(unittest.TestCase):
    def test_a_runner_generate_result_carries_the_engine_versions(self) -> None:
        runners._VERSIONS = {"python": "3.12.0", "torch": "2.9.0"}
        self.addCleanup(setattr, runners, "_VERSIONS", None)
        fake = types.SimpleNamespace(generate=lambda model, inputs, out, report: {"kind": "image", "files": ["a.png"], "seed": 7})
        with tempfile.TemporaryDirectory(prefix="ovs run 보고 ") as tmp, mock.patch.object(
            runners, "load", return_value=fake
        ), contextlib.redirect_stdout(io.StringIO()):
            result = engine_main.generate({"runner": "x", "out": str(Path(tmp) / "o"), "inputs": {}})
        self.assertEqual(result["engine"], {"python": "3.12.0", "torch": "2.9.0"})
        self.assertEqual((result["kind"], result["files"], result["seed"]), ("image", ["a.png"], 7))

    def run_runner(self, returns) -> object:
        runners._VERSIONS = {"python": "3.12.0"}
        self.addCleanup(setattr, runners, "_VERSIONS", None)
        fake = types.SimpleNamespace(generate=lambda model, inputs, out, report: returns)
        with tempfile.TemporaryDirectory(prefix="ovs run 보고 ") as tmp, mock.patch.object(
            runners, "load", return_value=fake
        ), contextlib.redirect_stdout(io.StringIO()):
            return engine_main.generate({"runner": "x", "out": str(Path(tmp) / "o"), "inputs": {}})

    def test_a_runner_result_that_is_not_a_dict_comes_back_unchanged(self) -> None:
        self.assertIsNone(self.run_runner(None))

    def test_an_adapter_recipe_result_carries_the_engine_versions(self) -> None:
        runners._VERSIONS = {"python": "3.12.0"}
        self.addCleanup(setattr, runners, "_VERSIONS", None)
        with tempfile.TemporaryDirectory(prefix="ovs adapter 어댑터 ") as tmp:
            recipe = Path(tmp) / "recipe"
            recipe.mkdir()
            (recipe / "adapter.py").write_text(
                "def generate(inputs, out, report):\n    return {'kind': 'image', 'files': ['a.png']}\n", encoding="utf-8"
            )
            job = {"model": "m", "recipe": str(recipe), "out": str(Path(tmp) / "o"), "inputs": {}}
            with contextlib.redirect_stdout(io.StringIO()):
                result = engine_main.generate(job)
            self.assertEqual(result, {"kind": "image", "files": ["a.png"], "engine": {"python": "3.12.0"}})
            (recipe / "adapter.py").write_text("def generate(inputs, out, report):\n    return None\n", encoding="utf-8")
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertIsNone(engine_main.generate({**job, "model": "n"}))


class Clock:
    """A clock the test moves by hand."""

    def __init__(self) -> None:
        self.now = 100.0

    def __call__(self) -> float:
        return self.now

    def tick(self, seconds: float) -> None:
        self.now += seconds


def timed_report(clock: Clock):
    from ovs_engine import engine

    said: list[dict] = []
    fake_engine = types.SimpleNamespace(say=lambda **kw: said.append(kw))
    import threading

    return engine.Report(fake_engine, "r1", threading.Event(), clock=clock), said


class StepCallbackTest(unittest.TestCase):
    def test_the_shared_step_callback_reports_each_step(self) -> None:
        from ovs_engine import util

        steps: list = []
        report = types.SimpleNamespace(progress=lambda f: None, step=lambda: steps.append(1))
        cb = util.step_callback(report, 4)
        for i in range(4):
            cb(None, i, None, {})
        self.assertEqual(len(steps), 4)

    def test_a_report_without_step_still_gets_progress(self) -> None:
        from ovs_engine import util

        seen: list = []
        cb = util.step_callback(types.SimpleNamespace(progress=seen.append), 2)
        cb(None, 0, None, {})
        self.assertEqual(len(seen), 1)


class TimingTest(unittest.TestCase):
    def test_timing_reports_phases_and_median_step(self) -> None:
        clock = Clock()
        report, _ = timed_report(clock)
        report.phase("load")
        clock.tick(10)
        report.phase("prompt")
        clock.tick(5)
        report.phase("steps")
        for seconds in (1, 3, 3, 3):
            clock.tick(seconds)
            report.step()
        report.phase("decode")
        clock.tick(4)
        t = report.timing()
        self.assertEqual(t["loadS"], 10.0)
        self.assertEqual(t["promptS"], 5.0)
        self.assertEqual(t["steps"], 4)
        self.assertEqual(t["stepS"], 3.0)  # the median of the steps after the first (which carries warm-up)
        self.assertEqual(t["decodeS"], 4.0)
        self.assertEqual(t["totalS"], 29.0)

    def test_timing_omits_phases_never_opened(self) -> None:
        clock = Clock()
        report, _ = timed_report(clock)
        report.phase("load")
        clock.tick(2)
        t = report.timing()
        self.assertEqual(t, {"loadS": 2.0, "totalS": 2.0})

    def test_one_step_is_its_own_time(self) -> None:
        clock = Clock()
        report, _ = timed_report(clock)
        report.phase("steps")
        clock.tick(7)
        report.step()
        t = report.timing()
        self.assertEqual((t["steps"], t["stepS"]), (1, 7.0))


if __name__ == "__main__":
    unittest.main()
