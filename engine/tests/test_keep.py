"""`python -m ovs_engine keep`: one adapter loaded once for a pipeline's calls (a recipe's `keepLoaded`). The adapter
here is a fake that writes down its loads; each kept call must give what a new process gives."""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ENGINE = Path(__file__).resolve().parent.parent

ADAPTER = '''
import os, random, subprocess, sys
from pathlib import Path

HERE = Path(__file__).parent
_STATE = {}


def _note(name, text):
    with open(HERE / name, "a", encoding="utf-8") as f:
        f.write(text + "\\n")


def _load(report):
    if "m" not in _STATE:
        report.message("Loading")
        random.random()  # as making a model's weights does
        _note("loads.txt", str(os.getpid()))
        _STATE["m"] = object()


def generate(inputs, out, report):
    _load(report)
    if inputs.get("exit"):
        print("the driver went away", file=sys.stderr, flush=True)
        os._exit(3)
    if inputs.get("bad"):
        raise ValueError("no such voice")
    if inputs.get("memory"):
        raise RuntimeError(inputs["memory"])
    if inputs.get("child"):  # a program that reads its stdin gets nothing, not the core's next job
        got = subprocess.run([sys.executable, "-c", "import sys; print(repr(sys.stdin.read()))"], stdout=subprocess.PIPE).stdout
        return {"kind": "audio", "files": [], "read": got.decode().strip()}
    if "seed" in inputs:
        random.seed(inputs["seed"])
    for i in range(4):
        report.progress((i + 1) / 4)
    name = "line.txt"
    (Path(out) / name).write_text(" ".join(f"{random.random():.6f}" for _ in range(5)), encoding="utf-8")
    return {"kind": "audio", "files": [name], "seed": inputs.get("seed")}
'''


class Kept:
    def __init__(self, test: "KeepTest") -> None:
        self.p = subprocess.Popen(
            [sys.executable, "-s", "-m", "ovs_engine", "keep"], cwd=ENGINE, env=test.env, encoding="utf-8",
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )
        test.addCleanup(self.close)

    def send(self, job: dict) -> None:
        self.p.stdin.write(json.dumps(job) + "\n")
        self.p.stdin.flush()

    def call(self, job: dict) -> list[dict]:
        """The lines a job answers, its result or error last."""
        self.send(job)
        lines = []
        for line in self.p.stdout:
            lines.append(json.loads(line))
            if "result" in lines[-1] or "error" in lines[-1]:
                break
        return lines

    def close(self) -> int:
        if not self.p.stdin.closed:
            try:
                self.p.stdin.close()
            except OSError:
                pass
        code = self.p.wait(20)
        self.p.stdout.close()
        self.p.stderr.close()
        return code


class KeepTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp(prefix="ovs-keep 유지-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.recipe = self.tmp / "voice"
        self.recipe.mkdir()
        (self.recipe / "adapter.py").write_text(ADAPTER, encoding="utf-8")
        self.env = {**os.environ, "PYTHONUTF8": "1", "PYTHONDONTWRITEBYTECODE": "1"}
        self.n = 0

    def job(self, inputs: dict, call: int = 1) -> dict:
        self.n += 1
        return {"recipe": str(self.recipe), "model": "voice", "inputs": inputs, "out": str(self.tmp / f"out-{self.n}"),
                "offline": True, "modelFiles": {}, "call": call}

    def fresh(self, inputs: dict) -> tuple[list[dict], str]:
        """The same call in a process of its own (`generate`), as a model that is not kept runs."""
        job = self.job(inputs)
        r = subprocess.run([sys.executable, "-s", "-m", "ovs_engine", "generate"], cwd=ENGINE, env=self.env,
                           input=json.dumps(job), capture_output=True, encoding="utf-8")
        return [json.loads(line) for line in r.stdout.splitlines()], self.text(job)

    def text(self, job: dict) -> str:
        return (Path(job["out"]) / "line.txt").read_text(encoding="utf-8")

    def loads(self) -> int:
        f = self.recipe / "loads.txt"
        return len(f.read_text(encoding="utf-8").splitlines()) if f.is_file() else 0

    def test_the_model_loads_once_and_each_call_is_as_in_a_new_process(self) -> None:
        kept = Kept(self)
        seeds = [7, 8, 7]
        jobs = [self.job({"seed": s}, i + 1) for i, s in enumerate(seeds)]
        got = [kept.call(j) for j in jobs]
        self.assertEqual(kept.close(), 0, "the end of stdin ends it")
        self.assertEqual(self.loads(), 1)
        for i, (job, lines, seed) in enumerate(zip(jobs, got, seeds)):
            alone, text = self.fresh({"seed": seed})
            self.assertEqual(self.text(job), text)
            self.assertEqual(lines[-1].pop("call"), i + 1)
            self.assertEqual(lines[-1], alone[-1], "the same result")
            bars = [[x["progress"] for x in y if "progress" in x] for y in (lines, alone)]
            self.assertEqual(bars[0], bars[1], "each call's progress starts again")

    def test_a_call_without_a_seed_does_not_repeat_the_last_one(self) -> None:
        kept = Kept(self)
        jobs = [self.job({"seed": 7}), self.job({}), self.job({"seed": 7}), self.job({})]
        for j in jobs:
            kept.call(j)
        self.assertNotEqual(self.text(jobs[1]), self.text(jobs[3]))

    def test_an_error_answers_and_ends_the_process(self) -> None:
        full = "The GPU ran out of memory"
        for inputs, words in [
            ({"bad": 1}, "no such voice"),
            ({"memory": "CUDA out of memory. Tried to allocate 3 GB"}, full),
            ({"memory": "MPS backend out of memory (MPS allocated: 1024.00 MiB, max allowed: 511.18 MiB)."}, full),
            ({"memory": "Invalid buffer size: 40.00 GiB"}, full),  # a Mac: one tensor larger than its GPU takes
        ]:
            kept = Kept(self)
            kept.call(self.job({"seed": 1}))
            last = kept.call(self.job(inputs, 2))[-1]
            self.assertIn(words, last["error"])
            self.assertEqual(last["call"], 2)
            self.assertEqual(kept.p.wait(20), 1)

    def test_a_crash_leaves_no_answer(self) -> None:
        kept = Kept(self)
        kept.call(self.job({"seed": 1}))
        self.assertEqual([x for x in kept.call(self.job({"exit": 1}, 2)) if "result" in x or "error" in x], [])
        self.assertEqual(kept.p.wait(20), 3)

    def test_a_program_the_adapter_starts_does_not_read_the_jobs(self) -> None:
        kept = Kept(self)
        kept.send(self.job({"child": 1}, 1))
        jobs = [self.job({"seed": 1}, 2), self.job({"seed": 1}, 3)]
        last = kept.call(jobs[0])[-1]  # sent while the program runs: the first job's answer
        self.assertEqual((last["call"], last["result"]["read"]), (1, "''"))
        self.assertEqual([x["call"] for x in (kept.call(jobs[1])[-1],)], [2])

    def test_torch_does_not_go_on_from_the_last_calls_seed(self) -> None:
        try:
            import torch
        except ImportError:
            self.skipTest("no torch")
        from ovs_engine import __main__ as main

        self.addCleanup(torch.set_rng_state, torch.get_rng_state())
        got = set()
        for _ in range(3):
            torch.manual_seed(5)
            main._as_fresh()
            got.add(torch.initial_seed())
        self.assertEqual(len(got), 3)
        self.assertNotIn(5, got)


if __name__ == "__main__":
    unittest.main()
