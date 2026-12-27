"""The engine process's protocol, driven through pipes with the fake family (no torch, no GPU)."""

from __future__ import annotations

import contextlib
import importlib.util
import io
import json
import os
import queue
import shutil
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

from ovs_engine import engine

FAKE = Path(__file__).resolve().parent / "fake_family"
EOF = object()


class ControlNetModel:
    """What a loaded ControlNet is, for the tests."""


class RecordingMover:
    def __init__(self) -> None:
        self.calls: list[tuple[str, object]] = []
        self.lock = threading.Lock()

    def _record(self, what: str, obj) -> None:
        with self.lock:
            self.calls.append((what, getattr(obj, "part", obj)))

    def to_gpu(self, obj):
        self._record("to_gpu", obj)
        return obj

    def to_ram(self, obj):
        self._record("to_ram", obj)
        return obj

    def drop(self, obj) -> None:
        self._record("drop", obj)

    def offload(self, obj):
        self._record("offload", obj)
        return obj


class Engine:
    """`engine.main` on a thread, its stdin and stdout real pipes."""

    def __init__(self, env: dict | None = None) -> None:
        self.mover = RecordingMover()
        in_r, in_w = os.pipe()
        out_r, out_w = os.pipe()
        self._to_engine = open(in_w, "w", encoding="utf-8")
        engine_in = open(in_r, "r", encoding="utf-8")
        engine_out = open(out_w, "w", encoding="utf-8")
        self._from_engine = open(out_r, "r", encoding="utf-8")
        self.lines: queue.Queue = queue.Queue()
        self.code: int | None = None

        def serve() -> None:
            try:
                self.code = engine.main(engine_in, engine_out, stderr=io.StringIO(), mover=self.mover, env=env or {})
            finally:
                engine_out.close()
                engine_in.close()

        def read() -> None:
            for line in self._from_engine:
                if line.strip():
                    self.lines.put(json.loads(line))
            self.lines.put(EOF)

        self._serve = threading.Thread(target=serve, daemon=True)
        self._read = threading.Thread(target=read, daemon=True)
        self._serve.start()
        self._read.start()

    def send(self, **msg) -> None:
        self._to_engine.write(json.dumps(msg) + "\n")
        self._to_engine.flush()

    # The first test that reports versions imports torch, which takes a busy PC a while.
    def next(self, timeout: float = 60.0) -> dict:
        line = self.lines.get(timeout=timeout)
        if line is EOF:
            raise AssertionError("the engine closed its output")
        return line

    def until(self, pred, timeout: float = 60.0) -> list[dict]:
        """Every line up to and including the first one `pred` accepts."""
        seen = []
        while True:
            line = self.next(timeout)
            seen.append(line)
            if pred(line):
                return seen

    def end_stdin(self) -> None:
        self._to_engine.close()

    def quit(self) -> int | None:
        try:
            self.send(op="quit")
        except (OSError, ValueError):
            pass  # stdin already ended
        self._serve.join(10)
        self._read.join(10)
        for f in (self._to_engine, self._from_engine):
            try:
                f.close()
            except OSError:
                pass  # a quit line still buffered for an engine that already closed its stdin
        return self.code


def ends(run_id: str):
    return lambda line: line.get("id") == run_id and ("result" in line or "error" in line)


class EngineTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp(prefix="ovs engine test "))
        self.engines: list[Engine] = []

    def tearDown(self) -> None:
        codes = [e.quit() for e in self.engines]
        shutil.rmtree(self.tmp, ignore_errors=True)
        self.assertEqual(codes, [0] * len(codes), "every engine exits 0")

    def hold(self, run_id: str, **pick) -> tuple[dict, Path]:
        """A run that reports once, then holds until cancelled or until the test creates its release file."""
        release = self.tmp / f"release-{run_id}"
        return self.run_msg(run_id, {"hold": True, "release": str(release)}, **pick), release

    def status(self, e: Engine) -> dict:
        e.send(op="status")
        return e.until(lambda line: "status" in line)[-1]["status"]

    def start(self, env: dict | None = None) -> Engine:
        e = Engine(env)
        self.engines.append(e)
        self.assertEqual(e.next(), {"ready": True})
        return e

    def run_msg(self, run_id: str, inputs: dict | None = None, **pick) -> dict:
        chosen = pick or {
            "text_encoder": {"variant": "bf16", "place": "gpu"},
            "transformer": {"variant": "bf16", "place": "gpu"},
            "vae": {"variant": "bf16", "place": "gpu"},
        }
        return {
            "op": "run",
            "id": run_id,
            "family": str(FAKE),
            "pick": chosen,
            "files": {part: str(self.tmp / "files" / part) for part in chosen},
            "inputs": inputs or {},
            "out": str(self.tmp / "out" / run_id),
        }

    def test_ready_then_run_result(self) -> None:
        e = self.start()
        e.send(**self.run_msg("r1"))
        lines = e.until(ends("r1"))
        progress = [line["progress"] for line in lines if "progress" in line]
        self.assertEqual(progress, [0.2, 0.4, 0.6, 0.8, 1.0])
        self.assertTrue(any(line.get("message") == "Fake run starting" for line in lines))
        self.assertTrue(all(line.get("id") == "r1" for line in lines))
        result = lines[-1]["result"]
        self.assertEqual(result["parts"], {"text_encoder": "bf16", "transformer": "bf16", "vae": "bf16"})
        self.assertTrue((self.tmp / "out" / "r1").is_dir())

    def test_a_family_computes_with_the_attention_its_gpu_needs(self) -> None:
        said = []

        @contextlib.contextmanager
        def needed():
            said.append("on")
            yield
            said.append("off")

        e = self.start()
        with mock.patch.object(engine.attention, "for_the_gpu", needed):
            msg, release = self.hold("r1")
            e.send(**msg)
            e.until(lambda line: line.get("progress") == 0.5)
            self.assertEqual(said, ["on"], "while it runs")
            release.touch()
            e.until(ends("r1"))
        self.assertEqual(said, ["on", "off"])

    def test_a_run_result_reports_the_variants_it_loaded_and_the_engine_versions(self) -> None:
        e = self.start()
        pick = {
            "text_encoder": {"variant": "bf16", "place": "gpu"},
            "transformer": {"variant": "q4", "place": "gpu"},
            "vae": {"variant": "bf16", "place": "gpu"},
        }
        e.send(**self.run_msg("r1", **pick))
        result = e.until(ends("r1"))[-1]["result"]
        self.assertEqual(result["variants"], {"text_encoder": "bf16", "transformer": "q4", "vae": "bf16"})
        self.assertEqual(result["parts"], result["variants"])  # the family's own keys stay
        self.assertIsInstance(result["engine"]["python"], str)
        self.assertTrue(set(result["engine"]) <= {"python", "torch", "diffusers", "transformers", "cuda"})

    def test_a_run_result_carries_its_timing_and_says_it(self) -> None:
        e = self.start()
        e.send(**self.run_msg("r1", {"phases": True}))
        lines = e.until(ends("r1"))
        timing = lines[-1]["result"]["timing"]
        self.assertEqual(set(timing), {"loadS", "promptS", "stepS", "steps", "decodeS", "totalS"})
        self.assertEqual(timing["steps"], 3)
        self.assertTrue(any(str(line.get("message", "")).startswith("timing: ") for line in lines))

    def test_cached_builds_once_for_the_same_key(self) -> None:
        # A retake with the same prompt (a new seed) skips the text encoder (spec 2026-12-19-model-speed-design.md).
        e = self.start()
        results = []
        for i, key in enumerate(["a fox", "a fox", "a whale"]):
            e.send(**self.run_msg(f"r{i}", {"cache": key}))
            results.append(e.until(ends(f"r{i}"))[-1]["result"])
        self.assertEqual([r["encoded"] for r in results], ["cond:a fox", "cond:a fox", "cond:a whale"])
        self.assertEqual(results[2]["encodes"] - results[0]["encodes"], 1, "the second fox came from the cache")

    def test_a_run_with_other_addons_does_not_reuse_the_cache(self) -> None:
        # A LoRA can carry text-encoder weights: the prompt encoded without it is not the one with it.
        e = self.start()
        lora = [{"id": "style", "kind": "lora", "strength": 0.8}]
        results = []
        for i, addons in enumerate([[], lora, lora]):
            e.send(**self.run_msg(f"r{i}", {"cache": "a fox", "addons": addons}))
            results.append(e.until(ends(f"r{i}"))[-1]["result"])
        self.assertEqual(results[1]["encodes"] - results[0]["encodes"], 1)
        self.assertEqual(results[2]["encodes"], results[1]["encodes"])

    def test_cache_keeps_eight_entries(self) -> None:
        e = self.start()
        counts = []
        for i in range(9):
            e.send(**self.run_msg(f"r{i}", {"cache": f"p{i}"}))
            counts.append(e.until(ends(f"r{i}"))[-1]["result"]["encodes"])
        e.send(**self.run_msg("again", {"cache": "p0"}))
        again = e.until(ends("again"))[-1]["result"]
        self.assertEqual(again["encodes"] - counts[0], 9, "p0 was the oldest of nine: built again")
        e.send(**self.run_msg("recent", {"cache": "p8"}))
        recent = e.until(ends("recent"))[-1]["result"]
        self.assertEqual(recent["encodes"], again["encodes"], "p8 is still kept")

    def test_unload_forgets_the_encoded_prompts_too(self) -> None:
        # An encoded prompt can sit on the GPU: "unload" frees the memory, so it goes with the parts.
        e = self.start()
        e.send(**self.run_msg("r1", {"cache": "a fox"}))
        first = e.until(ends("r1"))[-1]["result"]
        e.send(op="unload")
        e.until(lambda line: line.get("unloaded"))
        e.send(**self.run_msg("r2", {"cache": "a fox"}))
        second = e.until(ends("r2"))[-1]["result"]
        self.assertEqual(second["encodes"] - first["encodes"], 1, "encoded again after unload")

    def test_cache_forgets_when_the_family_changes(self) -> None:
        fam = self.tmp / "fam"
        shutil.copytree(FAKE, fam)
        e = self.start()

        def run(run_id: str) -> dict:
            msg = self.run_msg(run_id, {"cache": "a fox"})
            msg["family"] = str(fam)
            e.send(**msg)
            return e.until(ends(run_id))[-1]["result"]

        first = run("r1")
        py = fam / "family.py"
        os.utime(py, (py.stat().st_atime, py.stat().st_mtime + 10))
        second = run("r2")
        self.assertEqual(second["encodes"] - first["encodes"], 1)

    def test_an_updated_family_runs_its_new_code_on_parts_it_loaded(self) -> None:
        fam = self.tmp / "fam"
        shutil.copytree(FAKE, fam)
        e = self.start()

        def run(run_id: str) -> dict:
            e.send(**{**self.run_msg(run_id, {"cache": "a fox"}), "family": str(fam)})
            return e.until(ends(run_id))[-1]["result"]

        self.assertEqual(run("r1")["loads"]["vae"], 1)
        py = fam / "family.py"
        py.write_text(py.read_text(encoding="utf-8").replace("LOADS: dict[str, int] = {}", 'LOADS = {"vae": 40}'), encoding="utf-8")
        new = run("r2")
        self.assertEqual((new["loads"], new["builds"], new["encodes"]), ({"vae": 41, "text_encoder": 1, "transformer": 1}, 1, 1))
        self.assertEqual(run("r3")["loads"]["vae"], 41, "loaded once")

    def test_two_models_whose_makers_name_them_alike_share_no_parts(self) -> None:
        mine, theirs = self.tmp / "mine", self.tmp / "theirs"
        for d in (mine, theirs):
            shutil.copytree(FAKE, d)
        e = self.start()
        for i, (d, model) in enumerate([(mine, "fake"), (theirs, "ovs.fake"), (mine, "fake")]):
            e.send(**{**self.run_msg(f"r{i}"), "family": str(d), "familyId": model})
            lines = e.until(ends(f"r{i}"))
            self.assertEqual(lines[-1]["result"]["builds"], 1 if i < 2 else 2)
            e.send(op="status")
            parts = e.until(lambda line: "status" in line)[-1]["status"]["parts"]
            self.assertEqual({p["family"] for p in parts}, {model})

    def test_second_run_reuses_loaded_parts(self) -> None:
        e = self.start()
        e.send(**self.run_msg("r1"))
        first = e.until(ends("r1"))[-1]["result"]
        e.send(**self.run_msg("r2"))
        second = e.until(ends("r2"))[-1]["result"]
        self.assertEqual(first["loads"], {"text_encoder": 1, "transformer": 1, "vae": 1})
        self.assertEqual(second["loads"], {"text_encoder": 1, "transformer": 1, "vae": 1})
        self.assertEqual(second["builds"], 1)

    def controlnet_entry(self, id_: str = "cn") -> dict:
        folder = self.tmp / "add ons" / "컨트롤넷" / id_
        folder.mkdir(parents=True, exist_ok=True)
        (folder / "diffusion_pytorch_model.safetensors").write_bytes(b"\0" * (1024 * 1024))
        (folder / "config.json").write_text("{}", encoding="utf-8")
        return {"id": id_, "kind": "controlnet", "dir": str(folder), "class": "ControlNetModel", "image": "x.png", "strength": 0.8}

    def test_controlnet_is_loaded_once_kept_with_the_parts_and_given_to_the_run(self) -> None:
        loaded: list[str] = []

        def load(entry: dict):
            loaded.append(entry["id"])
            return ControlNetModel()

        e = self.start()
        with mock.patch("ovs_engine.addons.load_controlnet", side_effect=load):
            e.send(**self.run_msg("r1", {"addons": [self.controlnet_entry()]}))
            first = e.until(ends("r1"))[-1]["result"]
            e.send(**self.run_msg("r2", {"addons": [self.controlnet_entry()]}))
            second = e.until(ends("r2"))[-1]["result"]
        self.assertEqual(first["controlnets"], {"cn": "ControlNetModel"})
        self.assertEqual(second["controlnets"], {"cn": "ControlNetModel"})
        self.assertEqual(loaded, ["cn"], "kept between runs like a part")
        parts = {(p["family"], p["part"]): p for p in self.status(e)["parts"]}
        kept = parts[("addon", "cn")]
        self.assertEqual(kept["place"], "gpu", "with the denoiser on the GPU")
        self.assertAlmostEqual(kept["gb"], 1 / 1024, places=3)
        self.assertIn("to_gpu", [c[0] for c in e.mover.calls if isinstance(c[1], ControlNetModel)])

    def test_controlnet_follows_an_offloaded_denoiser_and_goes_on_unload(self) -> None:
        e = self.start()
        pick = {
            "text_encoder": {"variant": "bf16", "place": "gpu"},
            "transformer": {"variant": "bf16", "place": "offload"},
            "vae": {"variant": "bf16", "place": "gpu"},
        }
        with mock.patch("ovs_engine.addons.load_controlnet", side_effect=lambda entry: ControlNetModel()):
            e.send(**self.run_msg("r1", {"addons": [self.controlnet_entry()]}, **pick))
            e.until(ends("r1"))
        parts = {(p["family"], p["part"]): p for p in self.status(e)["parts"]}
        self.assertEqual(parts[("addon", "cn")]["place"], "ram")
        self.assertIn("offload", [c[0] for c in e.mover.calls if isinstance(c[1], ControlNetModel)])
        e.send(op="unload")
        e.until(lambda line: line.get("unloaded"))
        self.assertEqual(self.status(e)["parts"], [])

    def test_a_run_without_addons_has_no_controlnets(self) -> None:
        e = self.start()
        e.send(**self.run_msg("r1"))
        self.assertEqual(e.until(ends("r1"))[-1]["result"]["controlnets"], {})

    def test_another_variant_loads_that_part_and_builds_again(self) -> None:
        e = self.start()
        e.send(**self.run_msg("r1"))
        e.until(ends("r1"))
        pick = {
            "text_encoder": {"variant": "bf16", "place": "gpu"},
            "transformer": {"variant": "q4", "place": "gpu"},
            "vae": {"variant": "bf16", "place": "gpu"},
        }
        e.send(**self.run_msg("r2", **pick))
        result = e.until(ends("r2"))[-1]["result"]
        self.assertEqual(result["loads"], {"text_encoder": 1, "transformer": 2, "vae": 1})
        self.assertEqual(result["builds"], 2)
        self.assertEqual(result["parts"]["transformer"], "q4")

    def test_cancel_ends_run_as_cancelled(self) -> None:
        e = self.start()
        msg, _release = self.hold("r1")
        e.send(**msg)
        e.until(lambda line: "progress" in line)
        e.send(op="cancel", id="r1")
        last = e.until(ends("r1"))[-1]
        self.assertEqual(last, {"id": "r1", "error": "cancelled"})
        # The engine goes on: the next run works.
        e.send(**self.run_msg("r2"))
        self.assertIn("result", e.until(ends("r2"))[-1])

    def test_cancel_naming_another_run_is_ignored(self) -> None:
        e = self.start()
        msg, release = self.hold("r1")
        e.send(**msg)
        e.until(lambda line: "progress" in line)
        e.send(op="cancel", id="someone-else")
        e.send(op="status")  # answered after the cancel was read: by then a wrong cancel would have landed
        e.until(lambda line: "status" in line)
        release.touch()
        self.assertIn("result", e.until(ends("r1"))[-1])

    def test_park_and_unload_while_a_run_works_leave_its_parts_alone(self) -> None:
        e = self.start({"OVS_ENGINE_RAM_GB": "64"})
        q4 = {
            "text_encoder": {"variant": "bf16", "place": "gpu"},
            "transformer": {"variant": "q4", "place": "gpu"},
            "vae": {"variant": "bf16", "place": "gpu"},
        }
        e.send(**self.run_msg("r0", **q4))  # leaves transformer q4 loaded: not the next run's
        e.until(ends("r0"))
        msg, release = self.hold("r1")
        e.send(**msg)
        e.until(lambda line: "progress" in line)
        mine = {("text_encoder", "bf16"), ("transformer", "bf16"), ("vae", "bf16")}

        e.send(op="park")
        self.assertEqual(e.until(lambda line: "parked" in line)[-1], {"parked": True})
        places = {(p["part"], p["variant"]): p["place"] for p in self.status(e)["parts"]}
        self.assertEqual(places, {**{k: "gpu" for k in mine}, ("transformer", "q4"): "ram"})

        e.send(op="unload")
        self.assertEqual(e.until(lambda line: "unloaded" in line)[-1], {"unloaded": True})
        places = {(p["part"], p["variant"]): p["place"] for p in self.status(e)["parts"]}
        self.assertEqual(places, {k: "gpu" for k in mine})

        release.touch()
        result = e.until(ends("r1"))[-1]["result"]
        self.assertEqual(result["parts"], {"text_encoder": "bf16", "transformer": "bf16", "vae": "bf16"})
        self.assertNotIn(("drop", "text_encoder"), e.mover.calls)
        self.assertNotIn(("to_ram", "text_encoder"), e.mover.calls)

    def test_quit_while_a_run_works_cancels_it_and_drops_parts(self) -> None:
        e = Engine()
        self.assertEqual(e.next(), {"ready": True})
        msg, _release = self.hold("r1")
        e.send(**msg)
        e.until(lambda line: "progress" in line)
        e.send(op="quit")
        self.assertEqual(e.until(ends("r1"))[-1], {"id": "r1", "error": "cancelled"})
        self.assertEqual(e.quit(), 0)
        drops = {c[1] for c in e.mover.calls if c[0] == "drop"}
        self.assertEqual(drops, {"text_encoder", "transformer", "vae"})

    def test_end_of_stdin_while_a_run_works_cancels_it_and_drops_parts(self) -> None:
        e = Engine()
        self.assertEqual(e.next(), {"ready": True})
        msg, _release = self.hold("r1")
        e.send(**msg)
        e.until(lambda line: "progress" in line)
        e.end_stdin()
        self.assertEqual(e.until(ends("r1"))[-1], {"id": "r1", "error": "cancelled"})
        self.assertEqual(e.quit(), 0)
        drops = {c[1] for c in e.mover.calls if c[0] == "drop"}
        self.assertEqual(drops, {"text_encoder", "transformer", "vae"})

    def test_error_answers_and_engine_goes_on(self) -> None:
        e = self.start()
        e.send(**self.run_msg("bad", {"fail": True}))
        self.assertEqual(e.until(ends("bad"))[-1], {"id": "bad", "error": "boom"})
        e.send(**self.run_msg("good"))
        self.assertIn("result", e.until(ends("good"))[-1])

    def test_a_second_run_while_one_works_is_refused(self) -> None:
        e = self.start()
        msg, release = self.hold("r1")
        e.send(**msg)
        e.until(lambda line: "progress" in line)
        e.send(**self.run_msg("r2"))
        refused = e.until(lambda line: line.get("id") == "r2")[-1]
        self.assertIn("error", refused)
        release.touch()
        self.assertIn("result", e.until(ends("r1"))[-1])

    def test_status_is_answered_while_a_run_works(self) -> None:
        e = self.start()
        msg, release = self.hold("r1")
        e.send(**msg)
        e.until(lambda line: "progress" in line)
        e.send(op="status")
        seen = e.until(lambda line: "status" in line)
        self.assertFalse(any("result" in line for line in seen))  # answered before the run ended
        self.assertEqual({p["place"] for p in seen[-1]["status"]["parts"]}, {"gpu"})
        release.touch()
        self.assertIn("result", e.until(ends("r1"))[-1])

    def test_park_and_status(self) -> None:
        e = self.start({"OVS_ENGINE_RAM_GB": "64", "OVS_ENGINE_VRAM_CAP_GB": "24"})
        pick = {
            "text_encoder": {"variant": "bf16", "place": "ramThenGpu"},
            "transformer": {"variant": "bf16", "place": "gpu"},
            "vae": {"variant": "bf16", "place": "gpu"},
        }
        e.send(**self.run_msg("r1", **pick))
        e.until(ends("r1"))

        e.send(op="status")
        status = e.until(lambda line: "status" in line)[-1]["status"]
        parts = {p["part"]: p for p in status["parts"]}
        self.assertEqual(
            parts["transformer"], {"family": "fake", "part": "transformer", "variant": "bf16", "place": "gpu", "gb": 6}
        )
        self.assertEqual(parts["text_encoder"]["place"], "ram")
        self.assertEqual(parts["vae"]["place"], "gpu")
        self.assertIsNone(status["vramFreeGb"])  # no torch here
        self.assertEqual(status["ramGb"], 64)

        e.send(op="park")
        self.assertEqual(e.until(lambda line: "parked" in line)[-1], {"parked": True})
        e.send(op="status")
        status = e.until(lambda line: "status" in line)[-1]["status"]
        self.assertEqual({p["place"] for p in status["parts"]}, {"ram"})
        self.assertIn(("to_ram", "transformer"), e.mover.calls)

        e.send(op="unload")
        self.assertEqual(e.until(lambda line: "unloaded" in line)[-1], {"unloaded": True})
        e.send(op="status")
        self.assertEqual(e.until(lambda line: "status" in line)[-1]["status"]["parts"], [])

    def test_use_brings_a_ram_then_gpu_part_onto_the_gpu(self) -> None:
        e = self.start({"OVS_ENGINE_VRAM_CAP_GB": "24"})
        pick = {
            "text_encoder": {"variant": "bf16", "place": "ramThenGpu"},
            "transformer": {"variant": "bf16", "place": "gpu"},
            "vae": {"variant": "bf16", "place": "gpu"},
        }
        e.send(**self.run_msg("r1", **pick))
        e.until(ends("r1"))
        self.assertNotIn(("to_gpu", "text_encoder"), e.mover.calls)  # it waited in RAM

        e.send(**self.run_msg("r2", {"use": "text_encoder"}, **pick))
        result = e.until(ends("r2"))[-1]["result"]
        self.assertEqual(result["used"], "text_encoder")
        self.assertIn(("to_gpu", "text_encoder"), e.mover.calls)
        self.assertNotIn("drop", [c[0] for c in e.mover.calls])

    def test_use_parks_other_parts_to_make_room_and_drops_none(self) -> None:
        e = self.start({"OVS_ENGINE_VRAM_CAP_GB": "8.5", "OVS_ENGINE_RAM_GB": "64"})
        on_gpu = {"transformer": {"variant": "bf16", "place": "gpu"}, "vae": {"variant": "bf16", "place": "gpu"}}
        e.send(**self.run_msg("r0", **on_gpu))  # an earlier run left them on the GPU
        self.assertIn("result", e.until(ends("r0"))[-1])
        pick = {"text_encoder": {"variant": "bf16", "place": "ramThenGpu"}, **on_gpu}
        e.send(**self.run_msg("r1", {"use": "text_encoder"}, **pick))
        result = e.until(ends("r1"))[-1]["result"]
        self.assertEqual(result["used"], "text_encoder")
        self.assertIn(("to_gpu", "text_encoder"), e.mover.calls)
        self.assertIn("to_ram", [c[0] for c in e.mover.calls])  # something made room
        self.assertNotIn("drop", [c[0] for c in e.mover.calls])
        self.assertEqual(len(self.status(e)["parts"]), 3)

    def test_use_of_a_part_not_in_the_run_fails_the_run(self) -> None:
        e = self.start()
        pick = {"transformer": {"variant": "bf16", "place": "gpu"}}
        e.send(**self.run_msg("r1", {"use": "vae"}, **pick))
        self.assertIn("vae", e.until(ends("r1"))[-1]["error"])

    def test_use_of_a_part_bigger_than_the_budget_is_refused_and_nothing_moves(self) -> None:
        e = self.start({"OVS_ENGINE_VRAM_CAP_GB": "1.5"})
        pick = {
            "text_encoder": {"variant": "bf16", "place": "ramThenGpu"},
            "vae": {"variant": "bf16", "place": "gpu"},
        }
        e.send(**self.run_msg("r1", {"use": "text_encoder"}, **pick))
        error = e.until(ends("r1"))[-1]["error"]
        self.assertEqual(error, "text_encoder needs 2.0 GB of GPU memory; OVS may use 1.5 GB here")
        self.assertNotIn(("to_gpu", "text_encoder"), e.mover.calls)
        self.assertNotIn(("to_ram", "vae"), e.mover.calls)  # nothing was parked for a move that cannot happen

    def test_a_run_whose_gpu_parts_exceed_the_budget_is_refused_before_moving(self) -> None:
        e = self.start({"OVS_ENGINE_VRAM_CAP_GB": "5"})
        e.send(**self.run_msg("r1"))  # transformer 6 GB on a 5 GB budget
        error = e.until(ends("r1"))[-1]["error"]
        self.assertIn("needs", error)
        self.assertIn("5.0 GB", error)
        self.assertNotIn("to_gpu", [c[0] for c in e.mover.calls])

    def test_a_float32_decoder_is_sized_at_twice_its_bf16_figure(self) -> None:
        e = self.start()
        e.send(**self.run_msg("r1"))
        e.until(ends("r1"))
        parts = {p["part"]: p["gb"] for p in self.status(e)["parts"]}
        self.assertEqual(parts, {"text_encoder": 2, "transformer": 6, "vae": 1})  # the fake vae is 0.5 in bf16

    def test_park_drops_past_the_ram_ceiling(self) -> None:
        e = self.start({"OVS_ENGINE_RAM_GB": "3"})
        e.send(**self.run_msg("r1"))
        e.until(ends("r1"))
        e.send(op="park")
        e.until(lambda line: "parked" in line)
        e.send(op="status")
        parts = e.until(lambda line: "status" in line)[-1]["status"]["parts"]
        self.assertTrue(all(p["place"] == "ram" for p in parts))
        self.assertLessEqual(sum(p["gb"] for p in parts), 3)
        self.assertIn(("drop", "transformer"), e.mover.calls)

    def test_a_bad_line_answers_and_engine_goes_on(self) -> None:
        e = self.start()
        e._to_engine.write("not json\n")
        e._to_engine.flush()
        self.assertIn("error", e.next())
        e.send(op="frobnicate")
        self.assertIn("error", e.next())
        e.send(op="status")
        self.assertIn("status", e.next())

    def test_unknown_variant_fails_the_run(self) -> None:
        e = self.start()
        pick = {"transformer": {"variant": "q1", "place": "gpu"}}
        e.send(**self.run_msg("r1", **pick))
        last = e.until(ends("r1"))[-1]
        self.assertIn("q1", last["error"])

    def test_report_place_is_the_runs_pick_for_each_part(self) -> None:
        e = self.start({"OVS_ENGINE_VRAM_CAP_GB": "24"})
        pick = {
            "text_encoder": {"variant": "bf16", "place": "ramThenGpu"},
            "transformer": {"variant": "bf16"},  # no place: the GPU
            "vae": {"variant": "bf16", "place": "offload"},
        }
        e.send(**self.run_msg("r1", {"places": True}, **pick))
        result = e.until(ends("r1"))[-1]["result"]
        self.assertEqual(result["places"], {"text_encoder": "ramThenGpu", "transformer": "gpu", "vae": "offload"})

    def test_build_gets_the_runs_files(self) -> None:
        e = self.start()
        msg = self.run_msg("r1")
        msg["files"]["shared"] = str(self.tmp / "shared files")
        e.send(**msg)
        result = e.until(ends("r1"))[-1]["result"]
        self.assertEqual(result["shared"], str(self.tmp / "shared files"))

    def test_an_offload_part_is_offloaded_and_never_moved_to_the_gpu(self) -> None:
        e = self.start({"OVS_ENGINE_VRAM_CAP_GB": "8", "OVS_ENGINE_RAM_GB": "64"})
        pick = {
            "text_encoder": {"variant": "bf16", "place": "ramThenGpu"},
            "transformer": {"variant": "bf16", "place": "offload"},
            "vae": {"variant": "bf16", "place": "gpu"},
        }
        e.send(**self.run_msg("r1", {"route": True}, **pick))
        self.assertIn("result", e.until(ends("r1"))[-1])
        e.send(**self.run_msg("r2", {"route": True}, **pick))
        result = e.until(ends("r2"))[-1]["result"]
        self.assertEqual(result["loads"]["transformer"], 1)
        self.assertEqual(e.mover.calls.count(("offload", "transformer")), 1)  # once: it stays offloaded
        self.assertNotIn(("to_gpu", "transformer"), e.mover.calls)
        self.assertNotIn(("offload", "text_encoder"), e.mover.calls)
        places = {p["part"]: p["place"] for p in self.status(e)["parts"]}
        self.assertEqual(places["transformer"], "ram")  # an offloaded part lives in RAM

    def test_park_sends_a_ram_then_gpu_part_back_to_ram_after_its_use(self) -> None:
        e = self.start({"OVS_ENGINE_VRAM_CAP_GB": "24", "OVS_ENGINE_RAM_GB": "64"})
        pick = {
            "text_encoder": {"variant": "bf16", "place": "ramThenGpu"},
            "transformer": {"variant": "bf16", "place": "gpu"},
            "vae": {"variant": "bf16", "place": "gpu"},
        }
        e.send(**self.run_msg("r1", {"route": True}, **pick))
        self.assertIn("result", e.until(ends("r1"))[-1])
        te = [c[0] for c in e.mover.calls if c[1] == "text_encoder"]
        self.assertEqual(te, ["to_gpu", "to_ram"])
        places = {p["part"]: p["place"] for p in self.status(e)["parts"]}
        self.assertEqual(places, {"text_encoder": "ram", "transformer": "gpu", "vae": "gpu"})

    def test_gpu_parts_wait_for_their_turn_when_a_waiting_encoder_would_push_them_back(self) -> None:
        # The encoder computes first and the GPU cannot hold it beside the denoiser: moving the denoiser in before the
        # run only to park it again (a full copy in RAM) is what ran MiniMax H3 out of memory.
        e = self.start({"OVS_ENGINE_VRAM_CAP_GB": "7", "OVS_ENGINE_RAM_GB": "64"})
        pick = {
            "text_encoder": {"variant": "bf16", "place": "ramThenGpu"},
            "transformer": {"variant": "bf16", "place": "gpu"},
            "vae": {"variant": "bf16", "place": "gpu"},
        }
        e.send(**self.run_msg("r1", {"route": True}, **pick))
        self.assertIn("result", e.until(ends("r1"))[-1])
        moves = [c[0] for c in e.mover.calls if c[1] == "transformer"]
        self.assertEqual(moves, ["to_gpu"])

    def test_a_waiting_gpu_part_comes_in_once_the_encoder_is_parked_for_families_that_never_use_it(self) -> None:
        # LTX-2.5's family (written before the rules said to use every part) parks its encoder and then computes with
        # the transformer it expects on the GPU: held back for the encoder, it must come in right after.
        e = self.start({"OVS_ENGINE_VRAM_CAP_GB": "7", "OVS_ENGINE_RAM_GB": "64"})
        pick = {
            "text_encoder": {"variant": "bf16", "place": "ramThenGpu"},
            "transformer": {"variant": "bf16", "place": "gpu"},
        }
        e.send(**self.run_msg("r1", {"encode_then_park": True}, **pick))
        self.assertIn("result", e.until(ends("r1"))[-1])
        calls = [c for c in e.mover.calls if c[1] in ("text_encoder", "transformer")]
        self.assertEqual(calls, [("to_gpu", "text_encoder"), ("to_ram", "text_encoder"), ("to_gpu", "transformer")])

    def test_parking_another_part_does_not_bring_the_waiting_ones_in(self) -> None:
        # Only the encoder's park means the GPU is free for them: a park of anything else before the prompt pulled the
        # transformer in beside an 18 GB encoder (MiniMax H3 at 93% commit).
        e = self.start({"OVS_ENGINE_VRAM_CAP_GB": "7", "OVS_ENGINE_RAM_GB": "64"})
        pick = {
            "text_encoder": {"variant": "bf16", "place": "ramThenGpu"},
            "transformer": {"variant": "bf16", "place": "gpu"},
        }
        e.send(**self.run_msg("r1", {"park_others_first": True}, **pick))
        self.assertIn("result", e.until(ends("r1"))[-1])
        self.assertNotIn(("to_gpu", "transformer"), e.mover.calls)

    def test_another_models_parts_are_dropped_not_parked_to_make_room_for_the_next_run(self) -> None:
        # FLUX after LTX-2.5 in one engine: LTX's parts stayed and FLUX loaded on top, to 91% commit.
        e = self.start({"OVS_ENGINE_VRAM_CAP_GB": "8", "OVS_ENGINE_RAM_GB": "64"})
        e.send(**self.run_msg("r1", transformer={"variant": "bf16", "place": "gpu"}))
        self.assertIn("result", e.until(ends("r1"))[-1])
        e.mover.calls.clear()
        e.send(**self.run_msg("r2", transformer={"variant": "q4", "place": "gpu"}))
        self.assertIn("result", e.until(ends("r2"))[-1])
        self.assertIn(("drop", "transformer"), e.mover.calls)
        self.assertNotIn(("to_ram", "transformer"), e.mover.calls)

    def test_switching_to_another_model_frees_the_previous_models_parts_and_says_so(self) -> None:
        # A model's declared sizes miss what it really holds (LTX-2.5: 41 GB private), so room by sizes did not fire and
        # FLUX loaded on top of it to 92% commit. Another model: every part of the previous one goes first.
        other = self.tmp / "other_family"
        shutil.copytree(FAKE, other)
        spec = json.loads((other / "family.json").read_text(encoding="utf-8"))
        spec["id"] = "other"
        (other / "family.json").write_text(json.dumps(spec), encoding="utf-8")
        e = self.start({"OVS_ENGINE_RAM_GB": "64"})
        e.send(**self.run_msg("r1", transformer={"variant": "bf16", "place": "gpu"}))
        self.assertIn("result", e.until(ends("r1"))[-1])
        e.mover.calls.clear()
        msg = self.run_msg("r2", vae={"variant": "bf16", "place": "gpu"})
        msg["family"] = str(other)
        e.send(**msg)
        lines = e.until(ends("r2"))
        self.assertIn("result", lines[-1])
        self.assertIn(("drop", "transformer"), e.mover.calls)
        self.assertNotIn(("to_ram", "transformer"), e.mover.calls)
        said = [l["message"] for l in lines if "message" in l]
        self.assertTrue(any(m.startswith("Freed the previous model") for m in said), said)

    def test_a_dropped_encoder_leaves_the_waiting_parts_to_the_family(self) -> None:
        e = self.start({"OVS_ENGINE_VRAM_CAP_GB": "7", "OVS_ENGINE_RAM_GB": "64"})
        pick = {
            "text_encoder": {"variant": "bf16", "place": "ramThenGpu"},
            "transformer": {"variant": "bf16", "place": "gpu"},
        }
        e.send(**self.run_msg("r1", {"drop": "text_encoder"}, **pick))
        self.assertIn("result", e.until(ends("r1"))[-1])
        self.assertNotIn(("to_gpu", "transformer"), e.mover.calls)

    def test_gpu_parts_go_to_the_gpu_before_the_run_when_the_waiting_encoder_fits_beside_them(self) -> None:
        e = self.start({"OVS_ENGINE_VRAM_CAP_GB": "24", "OVS_ENGINE_RAM_GB": "64"})
        pick = {
            "text_encoder": {"variant": "bf16", "place": "ramThenGpu"},
            "transformer": {"variant": "bf16", "place": "gpu"},
            "vae": {"variant": "bf16", "place": "gpu"},
        }
        e.send(**self.run_msg("r1", {"places": True}, **pick))
        self.assertIn("result", e.until(ends("r1"))[-1])
        self.assertEqual([c[0] for c in e.mover.calls if c[1] == "transformer"], ["to_gpu"])

    def test_drop_frees_a_part_used_once_per_run_and_the_next_run_loads_it_again(self) -> None:
        # A big text encoder reads the prompt once: dropped, it holds neither the GPU nor RAM while the denoiser runs.
        e = self.start({"OVS_ENGINE_VRAM_CAP_GB": "24", "OVS_ENGINE_RAM_GB": "64"})
        pick = {
            "text_encoder": {"variant": "bf16", "place": "ramThenGpu"},
            "transformer": {"variant": "bf16", "place": "gpu"},
        }
        e.send(**self.run_msg("r1", {"drop": "text_encoder"}, **pick))
        self.assertIn("result", e.until(ends("r1"))[-1])
        self.assertIn(("drop", "text_encoder"), e.mover.calls)
        parts = {p["part"] for p in self.status(e)["parts"]}
        self.assertEqual(parts, {"transformer"})
        e.send(**self.run_msg("r2", {"drop": "text_encoder"}, **pick))
        result = e.until(ends("r2"))[-1]["result"]
        self.assertEqual(result["loads"]["text_encoder"], 2)
        self.assertEqual(result["loads"]["transformer"], 1)

    def test_an_offloaded_part_picked_for_the_gpu_later_is_loaded_again(self) -> None:
        e = self.start({"OVS_ENGINE_VRAM_CAP_GB": "24", "OVS_ENGINE_RAM_GB": "64"})
        offload = {"transformer": {"variant": "bf16", "place": "offload"}}
        e.send(**self.run_msg("r1", {"route": True}, **offload))
        self.assertIn("result", e.until(ends("r1"))[-1])
        gpu = {"transformer": {"variant": "bf16", "place": "gpu"}}
        e.send(**self.run_msg("r2", {"route": True}, **gpu))
        result = e.until(ends("r2"))[-1]["result"]
        self.assertEqual(result["loads"]["transformer"], 2)
        self.assertIn(("drop", "transformer"), e.mover.calls)
        self.assertEqual(e.mover.calls[-1], ("to_gpu", "transformer"))

    def test_each_runs_log_names_the_engine_it_ran_on(self) -> None:
        # Its first log line comes before any job, so a job's log never had it: each run says it itself.
        e = self.start()
        e.send(**self.run_msg("r1", transformer={"variant": "bf16", "place": "gpu"}))
        messages = [line["message"] for line in e.until(ends("r1")) if "message" in line]
        here = str(Path(engine.__file__).resolve().parent.parent)
        self.assertIn(f"Engine source: {here}", messages)

    def test_the_job_log_names_each_parts_variant_dtype_and_place(self) -> None:
        e = self.start({"OVS_ENGINE_VRAM_CAP_GB": "24"})
        pick = {
            "text_encoder": {"variant": "bf16", "place": "ramThenGpu"},
            "transformer": {"variant": "q4", "place": "gpu"},
            "vae": {"variant": "bf16", "place": "gpu"},
        }
        e.send(**self.run_msg("r1", **pick))
        messages = [line["message"] for line in e.until(ends("r1")) if "message" in line]
        self.assertIn(
            "Parts: text_encoder bf16 (bfloat16, ramThenGpu), transformer q4 (bfloat16, gpu), vae bf16 (float32, gpu)",
            messages,
        )

    @unittest.skipUnless(importlib.util.find_spec("numpy"), "needs numpy in the engine environment")
    def test_a_run_can_import_numpy_while_the_engine_waits_for_requests(self) -> None:
        # On Windows a blocking read of stdin holds the C runtime's lock on fd 0, and importing numpy on the run's
        # thread waited on it until the next request line came. A real process: the engine's own stdin is the pipe.
        engine_dir = Path(__file__).resolve().parents[1]
        proc = subprocess.Popen(
            [sys.executable, "-s", "-m", "ovs_engine", "engine"],
            cwd=engine_dir,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            env={**os.environ, "PYTHONPATH": str(engine_dir), "PYTHONUTF8": "1"},
            text=True,
            encoding="utf-8",
        )
        lines: queue.Queue = queue.Queue()
        threading.Thread(target=lambda: [lines.put(json.loads(x)) for x in proc.stdout if x.strip()], daemon=True).start()
        try:
            self.assertEqual(lines.get(timeout=30), {"ready": True})
            proc.stdin.write(json.dumps(self.run_msg("r1", {"import": "numpy"})) + "\n")
            proc.stdin.flush()
            while True:
                try:
                    line = lines.get(timeout=30)
                except queue.Empty:
                    self.fail("the run hung while importing numpy")
                if ends("r1")(line):
                    break
            self.assertIn("result", line)
        finally:
            proc.stdin.write(json.dumps({"op": "quit"}) + "\n")
            proc.stdin.close()
            try:
                proc.wait(30)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(10)
            proc.stdout.close()

    def test_quit_ends_the_process(self) -> None:
        e = Engine()
        self.assertEqual(e.next(), {"ready": True})
        self.assertEqual(e.quit(), 0)



class EngineSourceTest(unittest.TestCase):
    def test_the_engine_names_the_folder_it_runs_from_at_start(self) -> None:
        # A test run on the wrong engine (an old build's, not the one OVS_ENGINE names) looked like a failed fix: the
        # job log now says which one ran.
        err = io.StringIO()
        engine.main(io.StringIO(""), io.StringIO(), stderr=err, mover=object(), env={})
        here = str(Path(engine.__file__).resolve().parent.parent)
        self.assertIn(f"engine source: {here}", err.getvalue())

if __name__ == "__main__":
    unittest.main()
