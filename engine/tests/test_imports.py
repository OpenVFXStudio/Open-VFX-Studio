"""What a pipeline's code imports is checked before its job waits (`imports` command)."""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path

from ovs_engine.imports import check


def missing(code: str, **job) -> list[tuple[str, int]]:
    return [(m["module"], m["line"]) for m in check({"code": textwrap.dedent(code), **job})["missing"]]


class ImportsTest(unittest.TestCase):
    def test_names_what_is_not_here_with_its_line(self) -> None:
        code = """
        import json, nowhere.deep
        from ovs_engine import kit as k

        def read(path):
            from nowhere2 import read
            return read(path)

        class Reader:
            def __init__(self):
                import nowhere3

        def pipeline(kit, inputs):
            with open("x"):
                import nowhere4
            Reader(), read("x")
            import nowhere
        """
        self.assertEqual(missing(code), [("nowhere", 2), ("nowhere2", 6), ("nowhere3", 11), ("nowhere4", 15)])

    def test_an_import_the_run_can_do_without_is_left_to_it(self) -> None:
        code = """
        try:
            import nowhere
        except ImportError:
            nowhere = None
        try:
            import nowhere2
        except (OSError, ModuleNotFoundError):
            pass
        try:
            import nowhere3
        except ValueError:
            pass

        def never_called():
            import nowhere4

        def pipeline(kit, inputs):
            if inputs.get("fast"):
                import nowhere5
        """
        self.assertEqual(missing(code), [("nowhere3", 11)])

    def test_code_that_changes_where_python_looks_is_left_to_the_run(self) -> None:
        self.assertEqual(missing("import sys\nsys.path.append('x')\nimport nowhere\n"), [])
        self.assertEqual(missing("import importlib.util\nimport nowhere\n"), [])
        self.assertEqual(missing("import os\nos.path.join('x')\nimport nowhere\n"), [("nowhere", 3)])

    def test_says_which_model_has_it_in_its_own_environment(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            for i, site in enumerate(["Lib/site-packages", "lib/python3.12/site-packages"]):
                (Path(tmp) / str(i) / site / "soundfile_").mkdir(parents=True)
                (Path(tmp) / str(i) / site / "one_file.py").write_text("")
            envs = {"Voice": f"{tmp}/0", "Music": f"{tmp}/1", "Gone": f"{tmp}/2"}
            r = check({"code": "import soundfile_\nimport one_file\nimport nowhere\n", "envs": envs})
        self.assertEqual([m.get("models") for m in r["missing"]], [["Voice", "Music"], ["Voice", "Music"], None])

    def test_code_that_is_not_python_is_named_with_its_line(self) -> None:
        self.assertEqual(check({"code": "x = 1\ndef pipeline(kit:\n"})["syntax"]["line"], 2)
        self.assertEqual(check({"code": "x = 1\nreturn x\n"})["syntax"]["line"], 2)

    def test_the_command_answers_in_a_process_of_its_own(self) -> None:
        engine_dir = Path(__file__).resolve().parents[1]
        done = subprocess.run(
            [sys.executable, "-m", "ovs_engine", "imports"],
            input=json.dumps({"code": "import nowhere\n", "ask": ["json", "nowhere"]}),
            capture_output=True,
            text=True,
            cwd=engine_dir,
            env={**os.environ, "PYTHONPATH": str(engine_dir)},
        )
        r = json.loads(done.stdout.splitlines()[-1])["result"]
        self.assertEqual(r, {"missing": [{"module": "nowhere", "line": 1}], "there": ["json"]})


if __name__ == "__main__":
    unittest.main()
