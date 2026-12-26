"""A fresh engine after agent code (Open-VFX-Studio-dev plans/2026-12-11-model-engine-fresh-engine.md, Decisions 1–3):
the fingerprint of global Python state taken around each pipeline (ovs_engine/state.py), `changed: true` in the
pipeline's answer, and the `warm` op that loads given parts into RAM. Driven through pipes with the fake family; the
torch the pipelines change is a stand-in module (the real one only where a test says so)."""

from __future__ import annotations

import importlib.util
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import types
import unittest
from pathlib import Path
from unittest import mock

from ovs_engine import state
from tests.test_engine import FAKE, Engine, ends
from tests.test_kit import PICK, code

RAM_PICK = {part: {"variant": "bf16", "place": "ram"} for part in PICK}


def fake_torch() -> dict:
    """A stand-in torch (the names the fingerprint reads), as sys.modules entries."""
    torch = types.ModuleType("torch")
    nn = types.ModuleType("torch.nn")
    F = types.ModuleType("torch.nn.functional")
    F.gelu = lambda x: x
    F.scaled_dot_product_attention = lambda *a, **k: None
    nn.functional = F
    torch.nn = nn

    class TensorBase:
        def add(self, other):
            return self

    class Tensor(TensorBase):
        def to(self, *a, **k):
            return self

    torch.Tensor = Tensor
    torch.zeros = lambda *a: Tensor()
    flags = {"dtype": "torch.float32", "deterministic": False}
    torch.get_default_dtype = lambda: flags["dtype"]
    torch.set_default_dtype = lambda d: flags.__setitem__("dtype", d)
    torch.are_deterministic_algorithms_enabled = lambda: flags["deterministic"]
    torch.use_deterministic_algorithms = lambda on: flags.__setitem__("deterministic", bool(on))
    torch.cuda = types.SimpleNamespace(is_available=lambda: False)
    torch.backends = types.SimpleNamespace(
        cuda=types.SimpleNamespace(matmul=types.SimpleNamespace(allow_tf32=False)),
        cudnn=types.SimpleNamespace(allow_tf32=True, benchmark=False, deterministic=False),
    )
    return {"torch": torch, "torch.nn": nn, "torch.nn.functional": F}


def fake_lazy_diffusers() -> types.ModuleType:
    """A module that, as diffusers' _LazyModule does, sets a name on itself the first time it is asked for."""

    class Lazy(types.ModuleType):
        def __getattr__(self, name: str):
            if name.startswith("_"):
                raise AttributeError(name)
            made = type(name, (), {})
            setattr(self, name, made)
            return made

    d = Lazy("diffusers")
    d.DiffusionPipeline = type("DiffusionPipeline", (), {})
    return d


class FreshEngineTest(unittest.TestCase):
    """An engine on a thread of the test process: it imports no watched module of its own (the stand-in torch is the
    test's; ColdEngineTest runs real processes for that)."""

    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp(prefix="ovs fresh engine 새 엔진 "))
        self.engines: list[Engine] = []
        patcher = mock.patch.object(state, "import_watched", lambda: None)
        patcher.start()
        self.addCleanup(patcher.stop)

    def tearDown(self) -> None:
        codes = [e.quit() for e in self.engines]
        shutil.rmtree(self.tmp, ignore_errors=True)
        self.assertEqual(codes, [0] * len(codes), "every engine exits 0")

    def start(self) -> Engine:
        e = Engine()
        self.engines.append(e)
        self.assertEqual(e.next(), {"ready": True})
        return e

    def files(self) -> dict:
        return {part: str(self.tmp / "files" / part) for part in PICK}

    def family(self) -> dict:
        return {"family": str(FAKE), "pick": PICK, "files": self.files()}

    def pipeline(self, e: Engine, run_id: str, src: str) -> dict:
        e.send(
            op="pipeline",
            id=run_id,
            code=code(src),
            models={"fake": self.family()},
            addons={},
            inputs={},
            out=str(self.tmp / "out" / run_id),
        )
        return e.until(ends(run_id))[-1]

    def status(self, e: Engine) -> dict:
        e.send(op="status")
        return e.until(lambda line: "status" in line)[-1]["status"]

    def warm(self, e: Engine, warm_id: str, families: list) -> dict:
        e.send(op="warm", id=warm_id, families=families)
        return e.until(ends(warm_id))[-1]

    # The fingerprint and `changed`

    def test_fingerprint_same_after_a_pipeline_that_only_runs_models(self) -> None:
        with mock.patch.dict(sys.modules, fake_torch()):
            e = self.start()
            last = self.pipeline(
                e,
                "p1",
                """
                import torch
                import torch.nn.functional as F

                def pipeline(kit, inputs):
                    a = kit.run("fake", {"make": "red"})
                    kit.run("fake", {"make": "blue"})
                    F.gelu(torch.zeros(2).to("cpu").add(1))
                    kit.save_image(a.image())
                """,
            )
        self.assertIn("result", last, last)
        self.assertNotIn("changed", last["result"])
        self.assertNotIn("changed", last)

    def test_patched_torch_function_marks_changed(self) -> None:
        patches = {
            "a functional": "torch.nn.functional.scaled_dot_product_attention = lambda *a, **k: None",
            "a torch function": "torch.zeros = lambda *a: None",
            "a Tensor method of its own": "torch.Tensor.to = lambda self, *a, **k: self",
            "a Tensor method it inherits": "torch.Tensor.add = lambda self, other: self",
            "a removed name": "del torch.nn.functional.gelu",
            "torch itself": "sys.modules['torch'] = types.ModuleType('torch')",
        }
        for what, line in patches.items():
            with self.subTest(what), mock.patch.dict(sys.modules, fake_torch()):
                e = self.start()
                last = self.pipeline(
                    e,
                    "p1",
                    f"""
                    import sys, types
                    import torch
                    import torch.nn.functional

                    def pipeline(kit, inputs):
                        kit.save_image(kit.run("fake", {{"make": "red"}}).image())
                        {line}
                    """,
                )
                self.assertIn("result", last, last)
                self.assertIs(last["result"].get("changed"), True, last)

    def test_changed_global_flag_marks_changed(self) -> None:
        flags = {
            "default dtype": "torch.set_default_dtype('torch.float16')",
            "matmul tf32": "torch.backends.cuda.matmul.allow_tf32 = True",
            "cudnn tf32": "torch.backends.cudnn.allow_tf32 = False",
            "cudnn benchmark": "torch.backends.cudnn.benchmark = True",
            "cudnn deterministic": "torch.backends.cudnn.deterministic = True",
            "deterministic algorithms": "torch.use_deterministic_algorithms(True)",
        }
        for what, line in flags.items():
            with self.subTest(what), mock.patch.dict(sys.modules, fake_torch()):
                e = self.start()
                last = self.pipeline(
                    e,
                    "p1",
                    f"""
                    import torch

                    def pipeline(kit, inputs):
                        {line}
                        kit.save_image(kit.run("fake", {{"make": "red"}}).image())
                    """,
                )
                self.assertIs(last["result"].get("changed"), True, last)

    def test_importing_a_new_module_is_not_a_change(self) -> None:
        with mock.patch.dict(sys.modules, {**fake_torch(), "diffusers": fake_lazy_diffusers()}):
            e = self.start()
            last = self.pipeline(
                e,
                "p1",
                """
                import colorsys, fractions
                import torch
                from diffusers import AutoencoderKL, DiffusionPipeline

                def pipeline(kit, inputs):
                    torch.new_helper = lambda: 0  # a new name, not a changed one
                    kit.save_image(kit.run("fake", {"make": "red"}).image())
                """,
            )
        self.assertIn("result", last, last)
        self.assertNotIn("changed", last["result"])

    @unittest.skipUnless(
        importlib.util.find_spec("diffusers") and importlib.util.find_spec("transformers"),
        "needs diffusers and transformers in the engine environment",
    )
    def test_importing_a_real_diffusers_class_is_not_a_change(self) -> None:
        # Imported before the pipeline, as the engine does before its baseline (here import_watched is the test's).
        import diffusers  # noqa: F401
        import torch  # noqa: F401
        import transformers  # noqa: F401

        e = self.start()
        last = self.pipeline(
            e,
            "p1",
            """
            import torch
            from diffusers import AutoencoderKL

            def pipeline(kit, inputs):
                torch.nn.functional.relu(torch.zeros(4) + 1)
                kit.save_image(kit.run("fake", {"make": "red"}).image())
            """,
        )
        self.assertIn("result", last, last)
        self.assertNotIn("changed", last["result"])

    def test_failed_cancelled_and_exit_mark_changed(self) -> None:
        e = self.start()
        failed = self.pipeline(e, "p1", "def pipeline(kit, inputs):\n    raise ValueError('no')\n")
        self.assertIn("error", failed)
        self.assertIs(failed.get("changed"), True, failed)

        exited = self.pipeline(e, "p2", "def pipeline(kit, inputs):\n    exit(3)\n")
        self.assertIn("exit()", exited["error"])
        self.assertIs(exited.get("changed"), True, exited)

        e.send(
            op="pipeline",
            id="p3",
            code="def pipeline(kit, inputs):\n    kit.report.message('looping')\n    while True:\n        pass\n",
            models={},
            addons={},
            inputs={},
            out=str(self.tmp / "out" / "p3"),
        )
        e.until(lambda line: line.get("message") == "looping")
        e.send(op="cancel", id="p3")
        cancelled = e.until(ends("p3"))[-1]
        self.assertEqual(cancelled["error"], "cancelled")
        self.assertIs(cancelled.get("changed"), True, cancelled)

        # A family's own run that fails is answered as today.
        e.send(op="run", id="r1", family=str(FAKE), pick=PICK, files=self.files(), inputs={"fail": True}, out=str(self.tmp / "out" / "r1"))
        self.assertEqual(e.until(ends("r1"))[-1], {"id": "r1", "error": "boom"})

    def test_a_failed_pipeline_logs_its_traceback_once(self) -> None:
        from ovs_engine import engine as engines

        logged: list[str] = []
        with mock.patch.object(engines.Engine, "log", lambda _self, text: logged.append(text)):
            e = self.start()
            for run_id, body in (("p1", "exit(3)"), ("p2", "raise ValueError('no')")):
                with self.subTest(body):
                    logged.clear()
                    last = self.pipeline(e, run_id, f"def pipeline(kit, inputs):\n    {body}\n")
                    self.assertIn("error", last)
                    text = "".join(logged)
                    self.assertEqual(text.count("Traceback"), 1, text)
                    self.assertIn("pipeline.py", text)

    def test_fingerprint_is_fast(self) -> None:
        for name in ("torch", "diffusers"):
            if importlib.util.find_spec(name):
                __import__(name)  # the real modules when the engine environment has them
        state.fingerprint()
        took = []
        for _ in range(5):
            t = time.perf_counter()
            state.fingerprint()
            took.append(time.perf_counter() - t)
        self.assertLess(min(took), 0.05, took)
        if "torch" in sys.modules:
            self.assertGreater(len(state.fingerprint().ids), 100, "torch's names are read")

    # The warm op

    def test_warm_loads_parts_into_ram_and_reports(self) -> None:
        e = self.start()
        last = self.warm(e, "w1", [{"family": str(FAKE), "pick": RAM_PICK, "files": self.files()}])
        self.assertEqual(
            last,
            {
                "id": "w1",
                "result": {
                    "loaded": [{"family": str(FAKE), "part": part, "variant": "bf16"} for part in PICK],
                    "skipped": [],
                },
            },
        )
        parts = self.status(e)["parts"]
        self.assertEqual(sorted(p["part"] for p in parts), sorted(PICK))
        self.assertTrue(all(p["place"] == "ram" for p in parts), parts)
        self.assertFalse([c for c in e.mover.calls if c[0] == "to_gpu"], "a warm moves nothing to the GPU")
        # The next run finds them loaded.
        e.send(op="run", id="r1", family=str(FAKE), pick=PICK, files=self.files(), inputs={}, out=str(self.tmp / "out" / "r1"))
        result = e.until(ends("r1"))[-1]["result"]
        self.assertEqual(result["loads"], {"text_encoder": 1, "transformer": 1, "vae": 1})

    def test_warm_skips_a_missing_family_and_keeps_going(self) -> None:
        e = self.start()
        gone = str(self.tmp / "families" / "gone")
        bad_pick = {**RAM_PICK, "vae": {"variant": "fp4", "place": "ram"}}
        last = self.warm(
            e,
            "w1",
            [
                {"family": gone, "pick": {"transformer": {"variant": "bf16", "place": "ram"}}, "files": {}},
                {"family": str(FAKE), "pick": bad_pick, "files": self.files()},
            ],
        )
        result = last["result"]
        self.assertEqual(
            result["loaded"],
            [{"family": str(FAKE), "part": p, "variant": "bf16"} for p in ("text_encoder", "transformer")],
        )
        self.assertEqual([(s["family"], s["part"]) for s in result["skipped"]], [(gone, "transformer"), (str(FAKE), "vae")])
        self.assertTrue(all(isinstance(s["why"], str) and s["why"] for s in result["skipped"]), result)
        self.assertEqual(len(self.status(e)["parts"]), 2, "the engine is still up")

    def test_cancel_stops_a_warm(self) -> None:
        e = self.start()
        files = self.files()
        (self.tmp / "files").mkdir(parents=True)
        Path(files["text_encoder"] + ".hold").write_text("")
        e.send(op="warm", id="w1", families=[{"family": str(FAKE), "pick": RAM_PICK, "files": files}])
        self._wait_for(Path(files["text_encoder"] + ".loading"))
        e.send(op="cancel", id="w1")
        Path(files["text_encoder"] + ".release").write_text("")
        self.assertEqual(e.until(ends("w1"))[-1], {"id": "w1", "error": "cancelled"})
        self.assertEqual([p["part"] for p in self.status(e)["parts"]], ["text_encoder"], "no part after the cancel")

    def test_a_run_during_a_warm_cancels_it_and_runs(self) -> None:
        e = self.start()
        files = self.files()
        (self.tmp / "files").mkdir(parents=True)
        Path(files["text_encoder"] + ".hold").write_text("")
        e.send(op="warm", id="w1", families=[{"family": str(FAKE), "pick": RAM_PICK, "files": files}])
        self._wait_for(Path(files["text_encoder"] + ".loading"))
        e.send(op="run", id="r1", family=str(FAKE), pick=PICK, files=files, inputs={}, out=str(self.tmp / "out" / "r1"))
        Path(files["text_encoder"] + ".release").write_text("")
        lines = e.until(ends("r1"))
        ended = [line for line in lines if "result" in line or "error" in line]
        self.assertEqual(ended[0], {"id": "w1", "error": "cancelled"})
        self.assertIn("result", ended[1], ended)
        self.assertEqual(ended[1]["result"]["loads"], {"text_encoder": 1, "transformer": 1, "vae": 1})

    def test_a_cancel_of_a_run_waiting_on_a_warm_cancels_that_run(self) -> None:
        e = self.start()
        files = self.files()
        (self.tmp / "files").mkdir(parents=True)
        Path(files["text_encoder"] + ".hold").write_text("")
        e.send(op="warm", id="w1", families=[{"family": str(FAKE), "pick": RAM_PICK, "files": files}])
        self._wait_for(Path(files["text_encoder"] + ".loading"))
        e.send(op="run", id="r1", family=str(FAKE), pick=PICK, files=files, inputs={}, out=str(self.tmp / "out" / "r1"))
        e.send(op="cancel", id="r1")
        Path(files["text_encoder"] + ".release").write_text("")
        self.assertEqual(e.until(ends("r1"))[-1], {"id": "r1", "error": "cancelled"})

    def _wait_for(self, path: Path) -> None:
        end = time.monotonic() + 10
        while not path.exists():
            self.assertLess(time.monotonic(), end, f"never saw {path}")
            time.sleep(0.01)


class StateTest(unittest.TestCase):
    def test_only_modules_imported_before_are_compared(self) -> None:
        with mock.patch.dict(sys.modules, fake_torch()):
            sys.modules.pop("diffusers", None)
            before = state.fingerprint()
            sys.modules["diffusers"] = fake_lazy_diffusers()  # the engine imports it before its baseline when it can
            sys.modules["diffusers"].DiffusionPipeline = None
            self.assertFalse(state.changed(before))
            sys.modules["torch"].backends.cudnn.benchmark = True
            self.assertTrue(state.changed(before))

    def test_import_watched_imports_what_is_installed_and_skips_the_rest(self) -> None:
        with mock.patch.dict(sys.modules), mock.patch.object(state, "MODULES", ("json", "ovs_no_such_module_x")):
            sys.modules.pop("json", None)
            state.import_watched()
            self.assertIn("json", sys.modules)
            self.assertNotIn("ovs_no_such_module_x", sys.modules)

    def test_a_stand_in_torch_without_backends_is_read(self) -> None:
        with mock.patch.dict(sys.modules, {"torch": types.ModuleType("torch")}):
            before = state.fingerprint()
            self.assertFalse(state.changed(before))



REAL = all(importlib.util.find_spec(m) for m in ("torch", "diffusers", "transformers"))


@unittest.skipUnless(REAL, "needs torch, diffusers and transformers in the engine environment")
class ColdEngineTest(unittest.TestCase):
    """Real engine processes, which import nothing until their first pipeline or warm (as in OVS)."""

    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp(prefix="ovs cold engine 엔진 "))
        engine_dir = Path(__file__).resolve().parents[1]
        self.proc = subprocess.Popen(
            [sys.executable, "-s", "-m", "ovs_engine", "engine"],
            cwd=engine_dir,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            env={**os.environ, "PYTHONPATH": str(engine_dir), "PYTHONUTF8": "1"},
            text=True,
            encoding="utf-8",
        )
        self.assertEqual(self.next(), {"ready": True})

    def tearDown(self) -> None:
        try:
            self.send(op="quit")
            self.proc.stdin.close()
            self.proc.wait(30)
        except (OSError, ValueError, subprocess.TimeoutExpired):
            pass
        if self.proc.poll() is None:
            self.proc.kill()
            self.proc.wait(10)
        self.proc.stdout.close()
        shutil.rmtree(self.tmp, ignore_errors=True)

    def send(self, **msg) -> None:
        self.proc.stdin.write(json.dumps(msg) + "\n")
        self.proc.stdin.flush()

    def next(self) -> dict:
        line = self.proc.stdout.readline()
        self.assertTrue(line, "the engine closed its output")
        return json.loads(line)

    def until(self, pred) -> dict:
        while True:
            line = self.next()
            if pred(line):
                return line

    def pipeline(self, run_id: str, src: str) -> dict:
        self.send(op="pipeline", id=run_id, code=code(src), models={}, addons={}, inputs={}, out=str(self.tmp / run_id))
        return self.until(ends(run_id))

    def test_a_diffusers_class_import_in_an_engine_without_transformers_is_not_a_change(self) -> None:
        last = self.pipeline(
            "p1",
            """
            import sys
            from diffusers import AutoencoderKL

            def pipeline(kit, inputs):
                from PIL import Image
                kit.save_image(Image.new("RGB", (4, 4)))
            """,
        )
        self.assertIn("result", last, last)
        self.assertNotIn("changed", last["result"])

    def test_patching_torch_in_a_cold_engine_marks_changed(self) -> None:
        last = self.pipeline(
            "p1",
            """
            import torch

            def pipeline(kit, inputs):
                torch.manual_seed = lambda *a: None
                from PIL import Image
                kit.save_image(Image.new("RGB", (4, 4)))
            """,
        )
        self.assertIs(last["result"].get("changed"), True, last)

    def test_pipelines_after_a_warm_that_loaded_nothing_are_not_changed(self) -> None:
        self.send(op="warm", id="w1", families=[])
        self.assertEqual(self.until(ends("w1")), {"id": "w1", "result": {"loaded": [], "skipped": []}})
        for run_id in ("p1", "p2"):
            last = self.pipeline(
                run_id,
                """
                import sys
                assert "torch" in sys.modules and "transformers" in sys.modules, "the warm imported them"
                import torch

                def pipeline(kit, inputs):
                    torch.nn.functional.relu(torch.zeros(2) + 1)
                    from PIL import Image
                    kit.save_image(Image.new("RGB", (4, 4)))
                """,
            )
            self.assertIn("result", last, last)
            self.assertNotIn("changed", last["result"], run_id)


if __name__ == "__main__":
    unittest.main()
