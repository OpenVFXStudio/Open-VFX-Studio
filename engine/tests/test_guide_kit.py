"""The pipelines guide (playbooks/guide/pipelines.md) teaches the kit as built: every Python example parses, a whole
example defines `pipeline(kit, inputs)`, and every `kit.<name>` the guide names exists, called only with the keyword
arguments it takes and no more positional ones than it has."""

from __future__ import annotations

import ast
import inspect
import re
import textwrap
import unittest
import unittest.mock
from pathlib import Path

from ovs_engine.engine import Report
from ovs_engine.kit import Kit, Result

GUIDE = Path(__file__).resolve().parents[2] / "playbooks" / "guide" / "pipelines.md"
FIELDS = {"report", "out"}  # set on each Kit in __init__


def blocks() -> list[str]:
    text = GUIDE.read_text(encoding="utf-8")
    found = re.findall(r"^([ \t]*)```python\n(.*?)^[ \t]*```", text, re.M | re.S)
    return [textwrap.dedent(body) for _indent, body in found]


class GuideKitTest(unittest.TestCase):
    def test_every_example_parses_and_a_whole_one_defines_pipeline(self) -> None:
        found = blocks()
        self.assertGreaterEqual(len(found), 4, "three examples and the add-on snippet")
        whole = 0
        for src in found:
            tree = ast.parse(src, "pipeline.py")
            for node in ast.walk(tree):
                if isinstance(node, ast.FunctionDef) and node.name == "pipeline":
                    whole += 1
                    self.assertEqual([a.arg for a in node.args.args], ["kit", "inputs"], src)
        self.assertEqual(whole, 3, "the three examples")

    def test_every_kit_name_exists(self) -> None:
        text = GUIDE.read_text(encoding="utf-8")
        for name in set(re.findall(r"\bkit\.([A-Za-z_]+)", text)):
            self.assertTrue(name in FIELDS or hasattr(Kit, name), f"kit.{name} is in the guide but not in the kit")
        for name in set(re.findall(r"\bkit\.report\.([A-Za-z_]+)", text)):
            self.assertTrue(callable(getattr(Report, name, None)), f"kit.report.{name}")
        for name in ("image", "files", "kind", "data", "fps"):
            self.assertIn(name, text)
        self.assertTrue(callable(Result.image))

    def test_no_example_casts_the_shared_parts(self) -> None:
        # `from_pipe` casts every shared component of the cached pipeline to float32 in place (addons.py builds its
        # ControlNet pipeline with the class constructor for that reason): an example must never teach it.
        for src in blocks():
            for node in ast.walk(ast.parse(src)):
                if isinstance(node, ast.Attribute):
                    self.assertNotEqual(node.attr, "from_pipe", f"from_pipe in a guide example:\n{src}")

    def test_the_photo_example_takes_its_shape_from_the_photo(self) -> None:
        # Example 1 asks SDXL for the Shape (one of its form's choices) nearest the photo's, so the depth map is not
        # letterboxed into another shape.
        from PIL import Image

        src = next(b for b in blocks() if "depth-anything-v2-small" in b)

        class FakeKit:
            def __init__(self, size: tuple[int, int]) -> None:
                self.size, self.runs, self.saved = size, [], []

            def open(self, path):  # noqa: A003 - the kit's name
                return Image.new("RGB", self.size)

            def run(self, model, inputs=None, addons=None):
                self.runs.append((model, dict(inputs or {})))
                return Result("image", [Path("made.png")])

            def controlnet(self, id, image, strength=1.0, start=0.0, end=1.0, mode=None):
                return {"id": id}

            def save_image(self, img, name=None):
                self.saved.append(name)

        for size, shape in [((1024, 1024), "1:1"), ((1200, 1000), "1:1"), ((768, 1344), "9:16"), ((1920, 1080), "16:9"), ((1700, 1200), "16:9")]:
            kit = FakeKit(size)
            scope: dict = {}
            exec(compile(src, "pipeline.py", "exec"), scope)
            with unittest.mock.patch.object(Result, "image", lambda self, i=0: Image.new("RGB", (8, 8))):
                scope["pipeline"](kit, {"photo": "photo.png", "prompt": "a knight", "seed": 7})
            made = [inputs for model, inputs in kit.runs if "aspect" in inputs]
            self.assertEqual([m["aspect"] for m in made], [shape], f"{size}: {kit.runs}")

    def test_calls_fit_the_kit_signatures(self) -> None:
        for src in blocks():
            for node in ast.walk(ast.parse(src)):
                if not (isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute)):
                    continue
                owner = node.func.value
                if isinstance(owner, ast.Name) and owner.id == "kit":
                    fn = getattr(Kit, node.func.attr, None)
                    self.assertTrue(callable(fn), f"kit.{node.func.attr}")
                    params = list(inspect.signature(fn).parameters)
                    if params and params[0] == "self":
                        params = params[1:]
                elif isinstance(owner, ast.Attribute) and owner.attr == "report":
                    fn = getattr(Report, node.func.attr, None)
                    self.assertTrue(callable(fn), f"kit.report.{node.func.attr}")
                    params = list(inspect.signature(fn).parameters)[1:]
                else:
                    continue
                self.assertLessEqual(len(node.args), len(params), f"{node.func.attr}: {ast.unparse(node)}")
                for kw in node.keywords:
                    self.assertIn(kw.arg, params, f"{node.func.attr}: {ast.unparse(node)}")


if __name__ == "__main__":
    unittest.main()
