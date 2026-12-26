"""scripts/adapter-bundle.py: a maker's package becomes one file with only what a connection uses."""
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "adapter-bundle.py"


def bundle(files, start, own="import os\n{imports}\n\n{code}\n", **more):
    with tempfile.TemporaryDirectory() as folder:
        return _bundle(Path(folder), files, start, own, more)


def _bundle(tmp_path, files, start, own, more):
    for name, text in files.items():
        file = tmp_path / "maker" / name
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text, encoding="utf-8")
    (tmp_path / "own.py").write_text(own, encoding="utf-8")
    plan = {"root": str(tmp_path / "maker"), "start": start, "own": str(tmp_path / "own.py"), **more}
    (tmp_path / "plan.json").write_text(json.dumps(plan), encoding="utf-8")
    out = tmp_path / "adapter.py"
    ran = subprocess.run([sys.executable, str(SCRIPT), str(tmp_path / "plan.json"), str(out)], capture_output=True, text=True)
    if ran.returncode:
        raise AssertionError(ran.stderr)
    return out.read_text(encoding="utf-8")


def run(source):
    names = {}
    exec(compile(source, "adapter.py", "exec"), names)
    return names


class TheBundle(unittest.TestCase):
    def test_leaves_out_what_a_file_does_only_as_a_program(self):
        text = bundle({
            "pkg/a.py": "import math\n\n\ndef area():\n    return math.floor(4.5)\n\n\nif __name__ == '__main__':\n    import math\n    import socket\n    print(area())\n",
        }, ["pkg.a:area"])
        self.assertNotIn("__main__", text)
        self.assertEqual(run(text)["area"](), 4)

    def test_takes_only_what_is_reached_and_never_runs_the_package(self):
        text = bundle({
            "pkg/__init__.py": "raise RuntimeError('ran')\n",
            "pkg/a.py": "import math\nfrom .b import half\n\nSIZE = 4\n\n\ndef area():\n    return half(math.floor(SIZE + 0.5))\n\n\ndef unused():\n    return 'unused'\n",
            "pkg/b.py": "import socket\n\n\ndef half(x):\n    return x / 2\n",
        }, ["pkg.a:area"])
        self.assertNotIn("unused", text)
        self.assertNotIn("socket", text)
        self.assertLess(text.index("def half"), text.index("def area"))
        self.assertEqual(run(text)["area"](), 2)

    def test_two_things_of_one_name_stay_two(self):
        text = bundle({
            "pkg/__init__.py": "",
            "pkg/a.py": "from .b import other\n\n\ndef _size():\n    return 1\n\n\ndef both():\n    return _size(), other()\n",
            "pkg/b.py": "def _size():\n    return 2\n\n\ndef other():\n    return _size()\n",
        }, ["pkg.a:both"])
        self.assertEqual(run(text)["both"](), (1, 2))

    def test_leaves_out_methods_nobody_calls(self):
        text = bundle({
            "pkg/__init__.py": "",
            "pkg/a.py": "class Net:\n    def __init__(self):\n        self.x = 3\n\n    def forward(self):\n        return self.step()\n\n    def step(self):\n        return self.x\n\n    def train_all(self):\n        return 0\n",
        }, ["pkg.a:Net"])
        self.assertNotIn("train_all", text)
        self.assertEqual(run(text)["Net"]().forward(), 3)
