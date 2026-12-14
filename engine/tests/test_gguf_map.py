"""The memory-mapped GGUF loader: the same state dict as diffusers' own, without copying the file into RAM."""

from __future__ import annotations

import importlib.util
import tempfile
import unittest
from pathlib import Path

NEEDS = all(importlib.util.find_spec(m) for m in ("torch", "numpy", "gguf", "diffusers"))


@unittest.skipUnless(NEEDS, "needs torch, numpy, gguf and diffusers in the engine environment")
class GgufMapTest(unittest.TestCase):
    def setUp(self) -> None:
        import gguf
        import numpy as np

        self.dir = tempfile.TemporaryDirectory()
        self.file = Path(self.dir.name) / "tiny.gguf"
        w = gguf.GGUFWriter(str(self.file), "tiny")
        w.add_tensor("plain.weight", np.arange(6, dtype=np.float32).reshape(2, 3))
        w.add_tensor("half.weight", np.ones((4,), dtype=np.float16))
        q = gguf.quantize(np.linspace(-1, 1, 256, dtype=np.float32).reshape(1, 256), gguf.GGMLQuantizationType.Q8_0)
        w.add_tensor("quant.weight", q, raw_shape=q.shape, raw_dtype=gguf.GGMLQuantizationType.Q8_0)
        w.write_header_to_file()
        w.write_kv_data_to_file()
        w.write_tensors_to_file()
        w.close()

    def tearDown(self) -> None:
        import gc

        gc.collect()  # the memory map holds the file open on Windows
        self.dir.cleanup()

    def test_it_gives_the_same_state_dict_as_diffusers(self) -> None:
        import torch
        from diffusers.models.model_loading_utils import load_gguf_checkpoint

        from ovs_engine import gguf_map

        theirs = load_gguf_checkpoint(str(self.file))
        ours = gguf_map.load(str(self.file))
        self.assertEqual(sorted(ours), sorted(theirs))
        for name in theirs:
            self.assertEqual(type(ours[name]), type(theirs[name]), name)
            self.assertTrue(torch.equal(ours[name].as_subclass(torch.Tensor), theirs[name].as_subclass(torch.Tensor)), name)
            self.assertEqual(getattr(ours[name], "quant_type", None), getattr(theirs[name], "quant_type", None), name)
        del ours, theirs

    def test_install_points_diffusers_at_it(self) -> None:
        import diffusers.models.model_loading_utils as mlu

        from ovs_engine import gguf_map

        before = mlu.load_gguf_checkpoint
        try:
            gguf_map.install()
            gguf_map.install()  # once is enough; twice changes nothing
            self.assertIs(mlu.load_gguf_checkpoint, gguf_map.load)
        finally:
            mlu.load_gguf_checkpoint = before
