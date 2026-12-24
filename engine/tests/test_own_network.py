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
from PIL import Image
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


class MattePrecision(unittest.TestCase):
    """In which precision the background remover computes: half on NVIDIA; on a Mac half for OVS's own network, which was
    measured there, and full for a model a person added, which nobody tried; full on the processor."""

    def loaded(self, device: str, own: bool):
        seen = []

        class Net(nn.Conv2d):
            def to(self, *a, **k):  # this machine may have neither
                return self

            def forward(self, x):
                seen.append(x.dtype)
                return torch.zeros(1, 1, 4, 4)

        net = Net(3, 1, 1)
        added = mock.Mock()
        added.AutoModelForImageSegmentation.from_pretrained.return_value = net
        here = lambda t, *a, **k: t if a and a[0] == device else real(t, *a, **k)  # noqa: E731
        real = torch.Tensor.to
        with (
            mock.patch.object(matte, "device", lambda: device),
            mock.patch.object(matte, "own_network", lambda model: net if own else None),
            mock.patch.object(torch.Tensor, "to", here),
            mock.patch.dict(sys.modules, {"transformers": added}),
        ):
            got, _ = matte._load({"repo": "org/name", "revision": "a" * 40})
            matte._alpha(got, torch, Image.new("RGB", (8, 8)))
        return got.weight.dtype, seen[0]

    def test_by_device_and_by_whose_network_it_is(self) -> None:
        half, full = (torch.float16,) * 2, (torch.float32,) * 2
        for device, own, want in [
            ("cuda", True, half),
            ("cuda", False, half),
            ("mps", True, half),
            ("mps", False, full),
            ("cpu", True, full),
            ("cpu", False, full),
        ]:
            with self.subTest(device=device, own=own):
                self.assertEqual(self.loaded(device, own), want)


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
