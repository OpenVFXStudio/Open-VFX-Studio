"""A recipe that brings its model's network in adapter.py: what the runners load, and reading a TorchScript file's weights
as numbers only."""

from __future__ import annotations

import os
import pickle
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock

import torch
from torch import nn

from ovs_engine import util
from ovs_engine.runners import inpaint, matte, own_network

RECIPES = Path(__file__).resolve().parents[2] / "recipes"


class TorchScriptWeights(unittest.TestCase):
    def test_it_reads_every_weight_by_name(self) -> None:
        net = nn.Sequential(nn.Conv2d(3, 4, 3), nn.BatchNorm2d(4), nn.Sequential(nn.Linear(5, 2)))
        # Not laid out row by row, and not from its storage's start.
        net[2][0].weight.data = torch.arange(20.0).view(5, 4)[:, 1:3].t()
        with tempfile.TemporaryDirectory() as d:
            file = os.path.join(d, "net.pt")
            torch.jit.script(net).save(file)
            with mock.patch.object(torch.jit, "load", side_effect=AssertionError("run as a program")):
                found = util.torchscript_weights(file)
        want = net.state_dict()
        self.assertEqual(set(found), set(want))
        for k, v in want.items():
            self.assertTrue(torch.equal(found[k], v), k)

    def test_a_file_that_would_run_something_is_refused(self) -> None:
        class Bad:
            def __reduce__(self):
                return os.mkdir, (mark,)

        with tempfile.TemporaryDirectory() as d:
            mark = os.path.join(d, "ran")
            file = os.path.join(d, "net.pt")
            with zipfile.ZipFile(file, "w") as z:
                z.writestr("net/data.pkl", pickle.dumps(Bad()))
            with self.assertRaisesRegex(pickle.UnpicklingError, "mkdir, which OVS does not read"):
                util.torchscript_weights(file)
            self.assertFalse(os.path.exists(mark))


class OwnNetwork(unittest.TestCase):
    def model(self, d: str, **more) -> dict:
        return {"repo": "org/name", "revision": "a" * 40, "remoteCode": False, "files": {}, "recipe": d, "adapter": None, **more}

    def test_a_runner_loads_it_from_the_recipe_with_the_files_of_the_pinned_commit(self) -> None:
        with tempfile.TemporaryDirectory() as d, mock.patch.object(util, "snapshot", lambda repo, rev: f"{repo}@{rev[:2]}"):
            code = "import torch\nfrom torch import nn\n\ndef network(folder):\n    net = nn.Identity()\n    net.of = folder\n    return net\n"
            Path(d, "adapter.py").write_text(code, encoding="utf-8")
            # Neither transformers nor remote code has a part in it.
            with mock.patch.dict(sys.modules, {"transformers": None}), mock.patch.object(util, "device", lambda: "cpu"):
                with mock.patch.object(matte, "device", lambda: "cpu"), mock.patch.object(inpaint, "device", lambda: "cpu"):
                    self.assertEqual(matte._load(self.model(d))[0].of, "org/name@aa")
                    self.assertEqual(inpaint._load(self.model(d)).of, "org/name@aa")

    def test_a_recipe_without_one_has_none(self) -> None:
        with tempfile.TemporaryDirectory() as d:
            self.assertIsNone(own_network(self.model(d)))
            self.assertIsNone(own_network(self.model(d, recipe=None)))
            with self.assertRaisesRegex(RuntimeError, "no adapter.py"):
                inpaint._load(self.model(d))


class ShippedNetworks(unittest.TestCase):
    """They are built and called without weights (on the meta device): the shapes fit from end to end. That they give what
    the makers' networks give was measured picture by picture (2026-12-23, ovs-dev)."""

    def build(self, recipe: str, name: str) -> nn.Module:
        adapter = util.python_file(RECIPES / recipe / "adapter.py", recipe)
        with torch.device("meta"):
            return getattr(adapter, name)().eval()

    def test_lama(self) -> None:
        net = self.build("big-lama", "LaMa")
        with torch.no_grad():
            y = net(torch.zeros(1, 3, 64, 96, device="meta"), torch.zeros(1, 1, 64, 96, device="meta"))
        self.assertEqual(tuple(y.shape), (1, 3, 64, 96))

    def test_birefnet(self) -> None:
        net = self.build("birefnet", "BiRefNet")
        with torch.no_grad():
            y = net(torch.zeros(1, 3, 1024, 1024, device="meta"))
        self.assertEqual(tuple(y.shape), (1, 1, 1024, 1024))


if __name__ == "__main__":
    unittest.main()
