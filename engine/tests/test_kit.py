"""The `pipeline` op and the kit (ovs_engine/kit.py): agent-written pipeline code run in the engine, driven through
pipes with the fake family (no torch, no GPU). The protocol is the plan's Decision 1, the kit's names Decision 2
(Open-VFX-Studio-dev plans/2026-12-10-model-engine-stage-3c-kit-techniques.md)."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
import textwrap
import unittest
import wave
from pathlib import Path
from unittest import mock

from ovs_engine import kit as kits
from tests.test_engine import FAKE, Engine, ends

PICK = {
    "text_encoder": {"variant": "bf16", "place": "gpu"},
    "transformer": {"variant": "bf16", "place": "gpu"},
    "vae": {"variant": "bf16", "place": "gpu"},
}
VARIANTS = {"text_encoder": "bf16", "transformer": "bf16", "vae": "bf16"}


def code(src: str) -> str:
    return textwrap.dedent(src).lstrip("\n")


class KitTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp(prefix="ovs kit test 키트 "))
        self.engines: list[Engine] = []

    def tearDown(self) -> None:
        codes = [e.quit() for e in self.engines]
        shutil.rmtree(self.tmp, ignore_errors=True)
        self.assertEqual(codes, [0] * len(codes), "every engine exits 0")

    def start(self) -> Engine:
        e = Engine()
        self.engines.append(e)
        self.assertEqual(e.next(), {"ready": True})
        return e

    def family(self) -> dict:
        return {"family": str(FAKE), "pick": PICK, "files": {part: str(self.tmp / "files" / part) for part in PICK}}

    def msg(self, run_id: str, src: str, inputs: dict | None = None, models: dict | None = None, addons=None) -> dict:
        return {
            "op": "pipeline",
            "id": run_id,
            "code": code(src),
            "name": "a test pipeline",
            "models": models if models is not None else {"fake": self.family()},
            "addons": addons or {},
            "inputs": {"seed": 7, **(inputs or {})},
            "out": str(self.tmp / "out" / run_id),
        }

    def out(self, run_id: str) -> Path:
        return self.tmp / "out" / run_id

    def pipeline(self, e: Engine, run_id: str, src: str, **kw) -> dict:
        e.send(**self.msg(run_id, src, **kw))
        return e.until(ends(run_id))[-1]

    def run_msg(self, run_id: str) -> dict:
        return {
            "op": "run",
            "id": run_id,
            "family": str(FAKE),
            "pick": PICK,
            "files": {part: str(self.tmp / "files" / part) for part in PICK},
            "inputs": {},
            "out": str(self.out(run_id)),
        }

    # Running and saving

    def test_pipeline_runs_a_family_twice_and_saves(self) -> None:
        e = self.start()
        last = self.pipeline(
            e,
            "p1",
            """
            def pipeline(kit, inputs):
                a = kit.run("fake", {"make": "red", "seed": inputs["seed"]})
                b = kit.run("fake", {"make": "blue"})
                c = kit.run("other", {"make": "green"})
                kit.save_image(a.image(), "first")
                kit.save_image(b.image())
                assert a.kind == "image" and a.files[0].is_file(), a.files
                assert a.image().getpixel((0, 0)) == (255, 0, 0)
            """,
            models={"fake": self.family(), "other": self.family()},
        )
        result = last["result"]
        out = self.out("p1")
        self.assertEqual(
            result["outputs"],
            [{"kind": "image", "file": str(out / "first.png")}, {"kind": "image", "file": str(out / "image-2.png")}],
        )
        for o in result["outputs"]:
            self.assertTrue(Path(o["file"]).is_file())
        self.assertEqual(result["steps"], [{"model": "fake", "variants": VARIANTS}, {"model": "other", "variants": VARIANTS}])
        self.assertIsInstance(result["engine"]["python"], str)
        self.assertFalse((out / "_work").exists(), "the work folder goes when the pipeline ends")

    def test_the_family_gets_the_inputs_the_code_passes_and_no_seed_of_its_own(self) -> None:
        e = self.start()
        last = self.pipeline(
            e,
            "p1",
            """
            def pipeline(kit, inputs):
                r = kit.run("fake", {"make": "red", "prompt": inputs["prompt"]})
                assert r.data["inputs"] == {"make": "red", "prompt": "a cat"}, r.data["inputs"]
                kit.save_image(r.image())
            """,
            inputs={"prompt": "a cat"},
        )
        self.assertIn("result", last, last)

    def test_returned_list_keeps_only_those_saved_files(self) -> None:
        e = self.start()
        last = self.pipeline(
            e,
            "p1",
            """
            def pipeline(kit, inputs):
                img = kit.run("fake", {"make": "red"}).image()
                kit.save_image(img, "draft")
                best = kit.save_image(img, "best")
                return [best]
            """,
        )
        self.assertEqual(last["result"]["outputs"], [{"kind": "image", "file": str(self.out("p1") / "best.png")}])

    def test_returning_a_file_the_kit_did_not_save_is_an_error(self) -> None:
        e = self.start()
        last = self.pipeline(
            e,
            "p1",
            """
            def pipeline(kit, inputs):
                kit.save_image(kit.run("fake", {"make": "red"}).image())
                return ["C:/Windows/win.ini"]
            """,
        )
        self.assertIn("did not save", last["error"])

    def test_nothing_saved_is_an_error(self) -> None:
        e = self.start()
        last = self.pipeline(
            e,
            "p1",
            """
            def pipeline(kit, inputs):
                kit.run("fake", {"make": "red"})
            """,
        )
        self.assertIn("the pipeline saved nothing", last["error"])

    def test_save_names_stay_inside_out(self) -> None:
        e = self.start()
        last = self.pipeline(
            e,
            "p1",
            """
            def pipeline(kit, inputs):
                img = kit.run("fake", {"make": "red"}).image()
                for name in ["../x", "C:/x", "a/b", "..\\\\..\\\\y", "/etc/z", "CON", "", "   ", "x", "x", "a.jpg"]:
                    kit.save_image(img, name)
            """,
        )
        out = self.out("p1").resolve()
        files = [Path(o["file"]) for o in last["result"]["outputs"]]
        self.assertEqual(len(files), 11)
        self.assertEqual(len(set(files)), 11, "every save gets its own file")
        for f in files:
            self.assertEqual(f.resolve().parent, out, f)
            self.assertTrue(f.is_file(), f)
        self.assertFalse((self.tmp / "out" / "x.png").exists())
        names = [f.name for f in files]
        self.assertIn("x.png", names)
        self.assertIn("x-2.png", names)
        self.assertIn("a.jpg", names)
        self.assertNotIn("CON.png", names)

    def test_save_audio_writes_a_wav(self) -> None:
        e = self.start()
        last = self.pipeline(
            e,
            "p1",
            """
            import math
            def pipeline(kit, inputs):
                samples = [math.sin(i / 10) for i in range(1600)]
                kit.save_audio(samples, 16000, "tone")
                import numpy as np
                kit.save_audio(np.zeros((800, 2), np.float32), 8000)
            """,
            models={},
        )
        outputs = last["result"]["outputs"]
        self.assertEqual([o["kind"] for o in outputs], ["audio", "audio"])
        self.assertEqual(Path(outputs[0]["file"]).name, "tone.wav")
        with wave.open(outputs[0]["file"], "rb") as w:
            self.assertEqual((w.getnchannels(), w.getsampwidth(), w.getframerate(), w.getnframes()), (1, 2, 16000, 1600))
        with wave.open(outputs[1]["file"], "rb") as w:
            self.assertEqual((w.getnchannels(), w.getframerate(), w.getnframes()), (2, 8000, 800))
        self.assertEqual(last["result"]["steps"], [])

    @unittest.skipUnless(os.environ.get("OVS_FFMPEG"), "OVS_FFMPEG is not set")
    def test_open_audio_gives_what_save_audio_takes(self) -> None:
        e = self.start()
        last = self.pipeline(
            e,
            "p1",
            """
            import numpy as np
            from ovs_engine.kit import Result
            def pipeline(kit, inputs):
                t = np.arange(4410) / 44100
                both = np.stack([np.sin(t * 2000), np.zeros(4410)], 1) * 0.5
                first = kit.save_audio(both, 44100, "first")
                samples, rate = kit.open_audio(first)
                assert (samples.shape, samples.dtype, rate) == ((4410, 2), np.float32, 44100), (samples.shape, rate)
                assert np.abs(samples - both).max() < 1e-4
                again, rate = Result("audio", [first]).audio()
                assert np.array_equal(again, samples)
                second = kit.save_audio(kit.open_audio(Result("audio", [first]))[0], rate, "second")
                assert np.abs(kit.open_audio(second)[0] - samples).max() < 1e-4
                for bad in (kit.out / "none.wav", kit.save_image(np.zeros((8, 8, 3), np.uint8))):
                    try:
                        kit.open_audio(bad)
                    except RuntimeError as err:
                        assert "sound" in str(err), err
                    else:
                        raise AssertionError(bad)
            """,
            models={},
        )
        self.assertIn("result", last, last)

    def test_save_video_encodes_with_OVS_FFMPEG(self) -> None:
        # The encoding itself, without ffmpeg: the kit runs OVS's ffmpeg (OVS_FFMPEG) the way generic.py does.
        seen: list[list[str]] = []

        def fake_run(args, **kw):
            self.assertIsInstance(args, list, "arguments as a list, never a shell string")
            seen.append(list(args))
            Path(args[-1]).write_bytes(b"mp4")
            return subprocess.CompletedProcess(args, 0, b"", b"")

        out = self.tmp / "out 출력"
        k = kits.Kit(None, FakeReport(), {}, {}, out)
        ffmpeg = str(self.tmp / "ffmpeg 도구" / "ffmpeg.exe")
        from PIL import Image

        frames = [Image.new("RGB", (16, 16), c) for c in ("red", "green", "blue")]
        with mock.patch.dict(os.environ, {"OVS_FFMPEG": ffmpeg}), mock.patch("subprocess.run", fake_run):
            saved = k.save_video(frames, 12, "../clip")
        self.assertEqual(saved, out / "_clip.mp4")
        self.assertEqual(seen[0][0], ffmpeg)
        self.assertEqual(seen[0][seen[0].index("-framerate") + 1], "12")
        self.assertEqual(seen[0][-1], str(out / "_clip.mp4"))
        self.assertNotIn("libx264", seen[0])
        self.assertEqual(k.outputs(None), [{"kind": "video", "file": str(out / "_clip.mp4")}])

    def test_save_video_frames_share_one_size_and_odd_sizes_are_padded_even(self) -> None:
        from PIL import Image

        sizes: list[tuple] = []

        def fake_run(args, **kw):
            folder = Path(args[args.index("-i") + 1]).parent
            sizes.extend(Image.open(f).size for f in sorted(folder.glob("*.png")))
            Path(args[-1]).write_bytes(b"mp4")
            return subprocess.CompletedProcess(args, 0, b"", b"")

        k = kits.Kit(None, FakeReport(), {}, {}, self.tmp / "out")
        with mock.patch.dict(os.environ, {"OVS_FFMPEG": "ffmpeg"}), mock.patch("subprocess.run", fake_run):
            k.save_video([Image.new("RGB", (15, 9))] * 2, 24)
            with self.assertRaisesRegex(RuntimeError, "one size"):
                k.save_video([Image.new("RGB", (16, 16)), Image.new("RGB", (8, 8))], 24)
            with self.assertRaisesRegex(RuntimeError, "fps"):
                k.save_video([Image.new("RGB", (16, 16))], 0.5)
        self.assertEqual(sizes, [(16, 10), (16, 10)])

    def test_device_names_are_never_saved_as_they_are(self) -> None:
        for name in ["CONIN$", "conout$", "CON .x", "nul", "Lpt1.txt"]:
            stem, _ext = kits._safe_name(name, "image-1", kits.IMAGE_EXT, ".png")
            self.assertTrue(stem.startswith("_"), (name, stem))

    @unittest.skipUnless(os.environ.get("OVS_FFMPEG"), "needs OVS's ffmpeg (OVS_FFMPEG)")
    def test_save_video_uses_OVS_FFMPEG(self) -> None:
        e = self.start()
        last = self.pipeline(
            e,
            "p1",
            """
            from PIL import Image
            def pipeline(kit, inputs):
                frames = [Image.new("RGB", (64, 64), (i * 20, 0, 0)) for i in range(12)]
                kit.save_video(frames, 24, "clip")
            """,
            models={},
        )
        outputs = last["result"]["outputs"]
        self.assertEqual(outputs, [{"kind": "video", "file": str(self.out("p1") / "clip.mp4")}])
        self.assertGreater(Path(outputs[0]["file"]).stat().st_size, 0)

    # Errors

    def test_syntax_error_names_the_line(self) -> None:
        e = self.start()
        last = self.pipeline(
            e,
            "p1",
            """
            def pipeline(kit, inputs):
                x = 1
                y = (x +
            """,
        )
        self.assertRegex(last["error"], r"pipeline\.py line 3\b")
        e.send(**self.run_msg("r2"))
        self.assertIn("result", e.until(ends("r2"))[-1])

    def test_exception_is_an_error_and_the_engine_keeps_working(self) -> None:
        e = self.start()
        last = self.pipeline(
            e,
            "p1",
            """
            def helper():
                return 1 / 0

            def pipeline(kit, inputs):
                kit.run("fake", {"make": "red"})
                helper()
            """,
        )
        self.assertRegex(last["error"], r"pipeline\.py line 2\b")
        self.assertIn("division by zero", last["error"])
        e.send(**self.run_msg("r2"))
        self.assertIn("result", e.until(ends("r2"))[-1])
        last = self.pipeline(
            e,
            "p3",
            """
            def pipeline(kit, inputs):
                kit.save_image(kit.run("fake", {"make": "red"}).image())
            """,
        )
        self.assertIn("result", last)

    def test_exit_in_the_code_is_an_error_and_the_engine_keeps_working(self) -> None:
        e = self.start()
        for i, call in enumerate(["sys.exit(3)", "exit()", "raise KeyboardInterrupt", "raise GeneratorExit"]):
            last = self.pipeline(e, f"p{i}", f"import sys\ndef pipeline(kit, inputs):\n    {call}\n")
            self.assertRegex(last.get("error", ""), r"^pipeline\.py line 3: ", (call, last))
            if "exit" in call:
                self.assertIn("the pipeline called exit()", last["error"])
            e.send(**self.run_msg(f"r{i}"))
            self.assertIn("result", e.until(ends(f"r{i}"))[-1], call)

    def test_print_in_the_code_stays_off_the_protocol(self) -> None:
        # A real process: there the code's print and the engine's answers would share stdout.
        engine_dir = Path(__file__).resolve().parents[1]
        proc = subprocess.Popen(
            [sys.executable, "-s", "-m", "ovs_engine", "engine"],
            cwd=engine_dir,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            env={**os.environ, "PYTHONPATH": str(engine_dir), "PYTHONUTF8": "1"},
            text=True,
            encoding="utf-8",
        )
        try:
            msg = self.msg(
                "p1",
                """
                def pipeline(kit, inputs):
                    print("debugging 디버그")
                    kit.save_audio([0.0] * 100, 8000)
                """,
                models={},
            )
            proc.stdin.write(json.dumps(msg) + "\n")
            proc.stdin.flush()
            lines = []
            for raw in proc.stdout:  # every stdout line is the protocol's
                lines.append(json.loads(raw))
                if ends("p1")(lines[-1]):
                    break
            proc.stdin.write(json.dumps({"op": "quit"}) + "\n")
            proc.stdin.close()
            err = proc.stderr.read()
            proc.wait(30)
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait(10)
            proc.stdout.close()
            proc.stderr.close()
        self.assertIn("result", lines[-1], lines)
        self.assertIn("debugging 디버그", err)

    def test_no_pipeline_function_is_an_error(self) -> None:
        e = self.start()
        last = self.pipeline(e, "p1", "x = 1\n")
        self.assertIn("pipeline(kit, inputs)", last["error"])

    def test_undeclared_model_is_an_error(self) -> None:
        e = self.start()
        last = self.pipeline(
            e,
            "p1",
            """
            def pipeline(kit, inputs):
                kit.run("sdxl", {"prompt": "x"})
            """,
        )
        self.assertIn("sdxl", last["error"])
        self.assertIn("declare", last["error"])
        self.assertRegex(last["error"], r"line 2\b")

    def test_undeclared_addon_is_an_error(self) -> None:
        e = self.start()
        last = self.pipeline(
            e,
            "p1",
            """
            def pipeline(kit, inputs):
                kit.lora("someone-elses-lora")
            """,
        )
        self.assertIn("someone-elses-lora", last["error"])

    # Cancel

    def test_cancel_during_a_step(self) -> None:
        e = self.start()
        release = self.tmp / "release"
        e.send(
            **self.msg(
                "p1",
                """
                def pipeline(kit, inputs):
                    kit.run("fake", {"hold": True, "release": inputs["release"]})
                    kit.save_image(kit.run("fake", {"make": "red"}).image())
                """,
                inputs={"release": str(release)},
            )
        )
        e.until(lambda line: "progress" in line)
        e.send(op="cancel", id="p1")
        self.assertEqual(e.until(ends("p1"))[-1], {"id": "p1", "error": "cancelled", "changed": True})
        e.send(**self.run_msg("r2"))
        self.assertIn("result", e.until(ends("r2"))[-1])

    def test_cancel_stops_a_loop_with_no_kit_call(self) -> None:
        e = self.start()
        e.send(
            **self.msg(
                "p1",
                """
                def pipeline(kit, inputs):
                    kit.report.message("looping")
                    n = 0
                    while True: n += 1
                """,
            )
        )
        e.until(lambda line: line.get("message") == "looping")
        e.send(op="cancel", id="p1")
        self.assertEqual(e.until(ends("p1"), timeout=5)[-1], {"id": "p1", "error": "cancelled", "changed": True})
        e.send(**self.run_msg("r2"))
        self.assertIn("result", e.until(ends("r2"))[-1])

    def test_a_second_run_while_a_pipeline_works_is_refused(self) -> None:
        e = self.start()
        release = self.tmp / "release"
        e.send(
            **self.msg(
                "p1",
                """
                def pipeline(kit, inputs):
                    kit.save_image(kit.run("fake", {"hold": True, "release": inputs["release"], "make": "red"}).image())
                """,
                inputs={"release": str(release)},
            )
        )
        e.until(lambda line: "progress" in line)
        e.send(**self.run_msg("r2"))
        self.assertIn("one run at a time", e.until(lambda line: line.get("id") == "r2")[-1]["error"])
        release.touch()
        self.assertIn("result", e.until(ends("p1"))[-1])

    # One-shot models through the core (the ask callback)

    def ask_pipeline(self, e: Engine, run_id: str) -> dict:
        e.send(
            **self.msg(
                run_id,
                """
                def pipeline(kit, inputs):
                    kit.run("fake", {"make": "red"})
                    depth = kit.run("depth", {"image": inputs["photo"]})
                    kit.save_image(depth.image(), "depth")
                    assert depth.kind == "image" and len(depth.files) == 1, depth.files
                """,
                inputs={"photo": "C:/photos/me.png"},
                models={"fake": self.family(), "depth": {"oneShot": True}},
            )
        )
        lines = e.until(lambda line: "ask" in line or ends(run_id)(line))
        return lines[-1]

    def test_ask_round_trip(self) -> None:
        e = self.start()
        ask = self.ask_pipeline(e, "p1")
        self.assertEqual(ask["id"], "p1")
        self.assertEqual(ask["ask"], 1)
        self.assertEqual(ask["model"], "depth")
        self.assertEqual(ask["inputs"], {"image": "C:/photos/me.png"})
        ask_out = Path(ask["out"])
        self.assertTrue(ask_out.is_dir())
        self.assertTrue(ask_out.is_relative_to(self.out("p1")))
        places = {p["place"] for p in self.status(e)["parts"]}
        self.assertEqual(places, {"ram"}, "the engine parks its parts before asking")

        from PIL import Image

        Image.new("RGB", (4, 4), "white").save(ask_out / "control.png")
        e.send(op="answer", id="p1", ask=1, result={"kind": "image", "files": ["control.png"]})
        result = e.until(ends("p1"))[-1]["result"]
        self.assertEqual(result["outputs"], [{"kind": "image", "file": str(self.out("p1") / "depth.png")}])
        self.assertEqual(result["steps"], [{"model": "fake", "variants": VARIANTS}, {"model": "depth"}])

    def test_an_error_answer_raises_in_the_code(self) -> None:
        e = self.start()
        e.send(
            **self.msg(
                "p1",
                """
                def pipeline(kit, inputs):
                    try:
                        kit.run("depth", {"image": "x.png"})
                    except RuntimeError as err:
                        kit.report.message(f"caught: {err}")
                        raise
                """,
                models={"depth": {"oneShot": True}},
            )
        )
        ask = e.until(lambda line: "ask" in line)[-1]
        e.send(op="answer", id="p1", ask=ask["ask"], error="the depth model is not installed")
        lines = e.until(ends("p1"))
        self.assertIn({"id": "p1", "message": "caught: the depth model is not installed"}, lines)
        self.assertIn("the depth model is not installed", lines[-1]["error"])
        self.assertRegex(lines[-1]["error"], r"line 3\b")

    def test_odd_answers_write_nothing_and_a_null_error_is_a_result(self) -> None:
        e = self.start()
        ask = self.ask_pipeline(e, "p1")
        for odd in ([1], {"n": 1}, "1", True, None):
            e.send(op="answer", id="p1", ask=odd, result={})
        e.send(op="status")
        self.assertIn("status", e.next(), "nothing on stdout for answers with an odd ask")
        from PIL import Image

        Image.new("RGB", (4, 4), "white").save(Path(ask["out"]) / "control.png")
        e.send(op="answer", id="p1", ask=ask["ask"], result={"kind": "image", "files": ["control.png"]}, error=None)
        self.assertIn("result", e.until(ends("p1"))[-1])

    def test_numpy_values_in_a_one_shot_models_inputs_are_plain_json(self) -> None:
        e = self.start()
        e.send(
            **self.msg(
                "p1",
                """
                import numpy as np
                def pipeline(kit, inputs):
                    kit.run("depth", {"scale": np.float32(0.5), "box": np.array([1, 2]), "tags": {"a"}, "pair": (1, 2)})
                """,
                models={"depth": {"oneShot": True}},
            )
        )
        ask = e.until(lambda line: "ask" in line or ends("p1")(line))[-1]
        self.assertEqual(ask.get("inputs"), {"scale": 0.5, "box": [1, 2], "tags": ["a"], "pair": [1, 2]}, ask)
        e.send(op="cancel", id="p1")
        e.until(ends("p1"))

    def test_a_stray_answer_is_ignored(self) -> None:
        e = self.start()
        e.send(op="answer", id="nobody", ask=1, result={})
        e.send(op="status")
        self.assertIn("status", e.next(), "nothing on stdout for an answer no one waits for")

    def test_cancel_while_waiting_on_an_ask(self) -> None:
        e = self.start()
        self.ask_pipeline(e, "p1")
        e.send(op="cancel", id="p1")
        self.assertEqual(e.until(ends("p1"))[-1], {"id": "p1", "error": "cancelled", "changed": True})
        e.send(**self.run_msg("r2"))
        self.assertIn("result", e.until(ends("r2"))[-1])

    def test_a_kept_model_goes_before_a_family_runs(self) -> None:
        """A one-shot model declared `keepLoaded` stays with the core between its calls; before a family's run (or its
        parts) the kit asks the core to end it and waits, once."""
        e = self.start()
        e.send(
            **self.msg(
                "p1",
                """
                def pipeline(kit, inputs):
                    kit.run("voice", {"text": "a"})
                    kit.run("voice", {"text": "b"})
                    kit.run("fake", {"make": "red"})
                    kit.parts("fake")
                    kit.run("voice", {"text": "c"})
                    kit.run("depth", {"image": "x.png"})
                    r = kit.run("fake", {"make": "red"})
                    kit.save_image(r.image())
                """,
                models={
                    "fake": self.family(), "voice": {"oneShot": True, "keepLoaded": True}, "depth": {"oneShot": True}
                },
            )
        )
        asks = []
        while True:
            line = e.until(lambda x: "ask" in x or ends("p1")(x))[-1]
            if "ask" not in line:
                break
            asks.append(line)
            e.send(op="answer", id="p1", ask=line["ask"], result={"kind": "audio", "files": []})
        self.assertIn("result", line, line)
        self.assertEqual([a.get("model") or "release" for a in asks], ["voice", "voice", "release", "voice", "depth"])
        self.assertEqual(asks[2], {"id": "p1", "ask": 3, "release": True})

    def test_a_kept_model_whose_call_failed_still_goes_first(self) -> None:
        e = self.start()
        code = """
            def pipeline(kit, inputs):
                try:
                    kit.run("voice", {"text": "a"})
                except RuntimeError:
                    pass
                kit.save_image(kit.run("fake", {"make": "red"}).image())
            """
        e.send(**self.msg("p1", code, models={"fake": self.family(), "voice": {"oneShot": True, "keepLoaded": True}}))
        e.until(lambda x: "ask" in x)
        e.send(op="answer", id="p1", ask=1, error="its answer names no file")
        self.assertTrue(e.until(lambda x: "ask" in x or ends("p1")(x))[-1].get("release"))
        e.send(op="answer", id="p1", ask=2, result={})
        self.assertIn("result", e.until(ends("p1"))[-1])

    def test_addons_are_refused_for_a_one_shot_model(self) -> None:
        e = self.start()
        last = self.pipeline(
            e,
            "p1",
            """
            def pipeline(kit, inputs):
                kit.run("depth", {"image": "x.png"}, addons=[kit.lora("l")])
            """,
            models={"depth": {"oneShot": True}},
            addons={"l": self.lora_record()},
        )
        self.assertIn("add-ons", last["error"])

    def status(self, e: Engine) -> dict:
        e.send(op="status")
        return e.until(lambda line: "status" in line)[-1]["status"]

    # Add-ons

    def lora_record(self) -> dict:
        return {"id": "l", "name": "A LoRA", "kind": "lora", "dir": str(self.tmp / "lora"), "weight": "l.safetensors", "bytes": 10}

    def cn_record(self) -> dict:
        return {
            "id": "cn",
            "name": "Depth CN",
            "kind": "controlnet",
            "dir": str(self.tmp / "cn"),
            "class": "ControlNetModel",
            "bytes": 20,
        }

    def ip_record(self) -> dict:
        return {"id": "ip", "name": "IP", "kind": "ipadapter", "dir": str(self.tmp / "ip"), "weight": "ip.bin", "encoder": "enc", "bytes": 5}

    def test_lora_and_controlnet_entries_match_inputs_addons_shape(self) -> None:
        from PIL import Image

        out = self.tmp / "out"
        k = kits.Kit(None, FakeReport(), {}, {"l": self.lora_record(), "cn": self.cn_record(), "ip": self.ip_record()}, out)
        # What generate.rs puts in inputs["addons"] for each kind (id, name, kind, dir, strength, start, end, bytes,
        # and weight / encoder / class when the add-on has them; image for a ControlNet or an IP-Adapter).
        lora = k.lora("l", 0.7)
        self.assertEqual(
            lora,
            {"id": "l", "name": "A LoRA", "kind": "lora", "dir": str(self.tmp / "lora"), "weight": "l.safetensors", "bytes": 10,
             "strength": 0.7, "start": 0.0, "end": 1.0},
        )
        self.assertEqual(k.lora("l")["strength"], 1.0)

        cn = k.controlnet("cn", Image.new("RGB", (8, 8), "gray"), strength=1.2, start=0.1, end=0.8)
        image = Path(cn.pop("image"))
        self.assertEqual(
            cn,
            {"id": "cn", "name": "Depth CN", "kind": "controlnet", "dir": str(self.tmp / "cn"), "class": "ControlNetModel",
             "bytes": 20, "strength": 1.2, "start": 0.1, "end": 0.8},
        )
        self.assertTrue(image.is_file())
        self.assertEqual(image.parent, out / "_work")

        ip = k.ip_adapter("ip", str(image))
        self.assertEqual(ip["image"], str(image), "a path is used as it is")
        self.assertEqual((ip["kind"], ip["strength"], ip["encoder"]), ("ipadapter", 0.6, "enc"))

        with self.assertRaisesRegex(RuntimeError, "not a LoRA"):
            k.lora("cn")
        with self.assertRaisesRegex(RuntimeError, "strength"):
            k.lora("l", 5)
        with self.assertRaisesRegex(RuntimeError, "start"):
            k.controlnet("cn", str(image), start=0.9, end=0.2)

    def test_a_hand_made_addon_entry_is_rebuilt_from_the_declared_record(self) -> None:
        k = kits.Kit(None, FakeReport(), {}, {"l": self.lora_record(), "cn": self.cn_record()}, self.tmp / "out")
        forged = {"id": "l", "kind": "lora", "dir": "D:/other", "weight": "x.safetensors", "strength": 0.5, "start": 0}
        entry = k._entry(forged)
        self.assertEqual(entry, k.lora("l", 0.5), "only the per-call fields of a given entry are kept")
        with self.assertRaisesRegex(RuntimeError, "strength"):
            k._entry({"id": "l", "strength": 9})
        with self.assertRaisesRegex(RuntimeError, "picture"):
            k._entry({"id": "cn", "dir": "D:/other"})  # a ControlNet needs its picture
        with self.assertRaisesRegex(RuntimeError, "addons="):
            k._entry("l")
        with self.assertRaisesRegex(RuntimeError, "up to 5 LoRAs"):
            k._entries([k.lora("l")] * 6)
        with self.assertRaisesRegex(RuntimeError, "one ControlNet"):
            image = self.tmp / "map.png"
            from PIL import Image

            Image.new("RGB", (4, 4)).save(image)
            k._entries([k.controlnet("cn", str(image))] * 2)

    def test_a_forged_addon_dir_never_reaches_the_family(self) -> None:
        e = self.start()
        last = self.pipeline(
            e,
            "p1",
            """
            def pipeline(kit, inputs):
                r = kit.run("fake", {"make": "red", "addons": [{"id": "l", "dir": "D:/other", "strength": 0.3}]})
                assert r.data["inputs"]["addons"][0]["dir"] == inputs["dir"], r.data["inputs"]["addons"]
                assert r.data["inputs"]["addons"][0]["strength"] == 0.3
                kit.save_image(r.image())
            """,
            inputs={"dir": self.lora_record()["dir"]},
            addons={"l": self.lora_record()},
        )
        self.assertIn("result", last, last)

    def test_an_empty_addons_argument_clears_a_forged_inputs_addons(self) -> None:
        e = self.start()
        last = self.pipeline(
            e,
            "p1",
            """
            def pipeline(kit, inputs):
                forged = [{"id": "l", "kind": "lora", "dir": "D:/other", "strength": 9}]
                for empty in ([], ()):
                    r = kit.run("fake", {"make": "red", "addons": forged}, addons=empty)
                    assert r.data["inputs"]["addons"] == [], r.data["inputs"]["addons"]
                r = kit.run("fake", {"make": "red", "addons": [{"id": "l", "dir": "D:/other"}]}, addons=None)
                assert r.data["inputs"]["addons"][0]["dir"] == inputs["dir"], r.data["inputs"]["addons"]
                r = kit.run("fake", {"make": "red", "addons": None})
                assert r.data["inputs"]["addons"] == [], r.data["inputs"]["addons"]
                try:
                    kit.run("fake", {"make": "red", "addons": forged}, addons={})
                except RuntimeError as err:
                    assert "addons=" in str(err), err
                else:
                    raise AssertionError("addons={} was taken")
                kit.save_image(r.image())
            """,
            inputs={"dir": self.lora_record()["dir"]},
            addons={"l": self.lora_record()},
        )
        self.assertIn("result", last, last)

    def test_addons_reach_the_family_and_its_controlnet_is_loaded(self) -> None:
        class ControlNetModel:
            pass

        e = self.start()
        with mock.patch("ovs_engine.addons.load_controlnet", side_effect=lambda entry: ControlNetModel()), mock.patch(
            "ovs_engine.addons.size_gb", return_value=0.5
        ):
            last = self.pipeline(
                e,
                "p1",
                """
                def pipeline(kit, inputs):
                    edges = kit.canny(kit.run("fake", {"make": "red"}).image())
                    r = kit.run("fake", {"make": "blue", "prompt": "x"},
                                addons=[kit.lora("l", 0.5), kit.controlnet("cn", edges)])
                    assert [a["id"] for a in r.data["inputs"]["addons"]] == ["l", "cn"]
                    assert r.data["controlnets"] == {"cn": "ControlNetModel"}, r.data["controlnets"]
                    kit.save_image(r.image())
                """,
                addons={"l": self.lora_record(), "cn": self.cn_record()},
            )
        self.assertIn("result", last, last)

    # Low level

    def test_parts_pipe_and_decode(self) -> None:
        e = self.start()
        last = self.pipeline(
            e,
            "p1",
            """
            def pipeline(kit, inputs):
                parts = kit.parts("fake")
                assert sorted(parts) == ["text_encoder", "transformer", "vae"], parts
                assert parts["vae"].variant == "bf16"
                pipe = kit.pipe("fake")
                assert pipe["parts"]["vae"] is parts["vae"]
                assert kit.decode("fake", [1, 2]) == {"decoded": [1, 2]}
                kit.save_image(kit.open(kit.run("fake", {"make": "red"}).files[0]))
            """,
        )
        self.assertEqual(last["result"]["steps"], [{"model": "fake", "variants": VARIANTS}])

    def run_parts(self, e: Engine, run_id: str) -> dict:
        e.send(**self.run_msg(run_id))
        last = e.until(ends(run_id))[-1]
        self.assertIn("result", last, last)
        return last["result"]

    def test_raw_parts_are_loaded_again_after_the_pipeline_success_or_failure(self) -> None:
        # Agent code that reaches parts through kit.pipe / kit.parts may change them (a dtype round trip, a patched
        # module): when the pipeline ends they are dropped, so the next run loads them clean.
        e = self.start()
        before = self.run_parts(e, "r0")["loads"]
        for n, (via, tail) in enumerate(
            [
                ('kit.pipe("fake")["parts"]["vae"]', "kit.save_image(kit.open(kit.run('fake', {'make': 'red'}).files[0]))"),
                ('kit.parts("fake")["vae"]', "raise ValueError('after the change')"),
            ]
        ):
            last = self.pipeline(
                e,
                f"p{n}",
                f"""
                def pipeline(kit, inputs):
                    {via}.variant = "changed"
                    {tail}
                """,
            )
            self.assertEqual("result" in last, n == 0, last)
            result = self.run_parts(e, f"r{n + 1}")
            self.assertEqual(result["parts"]["vae"], "bf16", f"{via}: the next run gets a fresh part")
            loads = result["loads"]
            self.assertEqual(
                {p: loads[p] - before[p] for p in loads},
                {"text_encoder": 1, "transformer": 1, "vae": 1},
                f"{via}: every part of the raw model is loaded again",
            )
            before = loads

    def test_environment_and_sys_path_are_put_back_after_the_pipeline(self) -> None:
        e = self.start()
        last = self.pipeline(
            e,
            "p1",
            """
            import os, sys
            def pipeline(kit, inputs):
                os.environ["OVS_KIT_TEST_LEFT"] = "1"
                sys.path.append("left by a pipeline")
                raise ValueError("after the change")
            """,
        )
        self.assertIn("error", last, last)
        last = self.pipeline(
            e,
            "p2",
            """
            import os, sys
            def pipeline(kit, inputs):
                assert "OVS_KIT_TEST_LEFT" not in os.environ
                assert "left by a pipeline" not in sys.path
                kit.save_image(kit.open(kit.run("fake", {"make": "red"}).files[0]))
            """,
        )
        self.assertIn("result", last, last)

    def test_parts_a_pipeline_only_runs_stay_loaded(self) -> None:
        e = self.start()
        before = self.run_parts(e, "r0")["loads"]
        last = self.pipeline(
            e,
            "p1",
            """
            def pipeline(kit, inputs):
                kit.save_image(kit.open(kit.run("fake", {"make": "red"}).files[0]))
            """,
        )
        self.assertIn("result", last, last)
        self.assertEqual(self.run_parts(e, "r1")["loads"], before, "kit.run steps keep their parts")

    def test_decode_is_an_error_for_a_family_without_one(self) -> None:
        import types

        spec = types.SimpleNamespace(id="plain", module=types.SimpleNamespace())  # a family.py with no decode
        engine = types.SimpleNamespace(_ready_family=lambda report, spec_req, inputs: (spec, {}, object()))
        k = kits.Kit(engine, FakeReport(), {"plain": self.family()}, {}, self.tmp / "out")
        with self.assertRaisesRegex(RuntimeError, "the plain family \\(plain\\) has no decode"):
            k.decode("plain", None)
        with self.assertRaisesRegex(RuntimeError, "did not declare the model 'nothing'"):
            k.decode("nothing", None)
        k = kits.Kit(engine, FakeReport(), {"depth": {"oneShot": True}}, {}, self.tmp / "out")
        with self.assertRaisesRegex(RuntimeError, "one-shot"):
            k.parts("depth")


class FakeReport:
    cancelled = False

    def check(self) -> None:
        pass

    def progress(self, fraction: float) -> None:
        pass

    def message(self, text: str) -> None:
        pass


if __name__ == "__main__":
    unittest.main()
