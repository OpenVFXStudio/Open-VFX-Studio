"""Linear layers that keep their weights in fp8 and multiply in fp8 on cards that can (RTX 40 and 50), so a quantized
model is not unpacked to bfloat16 on every step (spec 2026-12-19-model-speed-design.md in ovs-dev). On a CPU, an older
card or an odd shape they take the plain path: unpack, then a bfloat16 multiply.

GPU tests run only with OVS_GPU_TESTS=1 (the GPU may be busy with the user's own work)."""

from __future__ import annotations

import os
import shutil
import tempfile
import unittest
from pathlib import Path

import torch
from torch import nn

from ovs_engine import fastlinear

GPU = os.environ.get("OVS_GPU_TESTS") == "1" and torch.cuda.is_available()


def close(a: torch.Tensor, b: torch.Tensor) -> tuple[float, float]:
    """(cosine similarity, relative error of the norm) of two outputs."""
    a, b = a.float().flatten(), b.float().flatten()
    cos = torch.nn.functional.cosine_similarity(a, b, dim=0).item()
    rel = ((a - b).norm() / b.norm()).item()
    return cos, rel


class Block(nn.Module):
    def __init__(self) -> None:
        super().__init__()
        self.to_q = nn.Linear(64, 64)
        self.ff = nn.Sequential(nn.Linear(64, 128), nn.GELU(), nn.Linear(128, 64))
        self.norm = nn.LayerNorm(64)


class Model(nn.Module):
    def __init__(self) -> None:
        super().__init__()
        self.proj_in = nn.Linear(16, 64)
        self.blocks = nn.ModuleList([Block(), Block()])
        self.proj_out = nn.Linear(64, 16)


class QuantizeTest(unittest.TestCase):
    def test_quantize_replaces_linears_and_keeps_skipped(self) -> None:
        torch.manual_seed(0)
        m = Model()
        n = fastlinear.quantize(m, "fp8")
        self.assertEqual(n, 6)  # 3 per block; proj_in and proj_out stay
        self.assertIsInstance(m.proj_in, nn.Linear)
        self.assertIsInstance(m.proj_out, nn.Linear)
        self.assertIsInstance(m.blocks[0].to_q, fastlinear.Fp8Linear)
        self.assertIsInstance(m.blocks[1].ff[2], fastlinear.Fp8Linear)
        self.assertEqual(m.blocks[0].to_q.weight.dtype, torch.float8_e4m3fn)

    def test_an_unknown_format_is_refused(self) -> None:
        with self.assertRaises(ValueError):
            fastlinear.quantize(Model(), "fp4")


class Fp8LinearTest(unittest.TestCase):
    def setUp(self) -> None:
        torch.manual_seed(0)

    def test_fallback_matches_bf16_on_cpu(self) -> None:
        lin = nn.Linear(256, 512)
        x = torch.randn(32, 256)
        q = fastlinear.Fp8Linear.from_linear(lin)
        cos, rel = close(q(x.to(torch.bfloat16)), lin(x))
        self.assertGreaterEqual(cos, 0.999)
        self.assertLessEqual(rel, 0.05)

    def test_a_3d_input_keeps_its_shape(self) -> None:
        q = fastlinear.Fp8Linear.from_linear(nn.Linear(64, 32))
        self.assertEqual(q(torch.randn(2, 5, 64, dtype=torch.bfloat16)).shape, (2, 5, 32))

    def test_odd_shapes_take_the_plain_path(self) -> None:
        self.assertFalse(fastlinear.shape_ok(30, 64))
        self.assertFalse(fastlinear.shape_ok(64, 30))
        self.assertTrue(fastlinear.shape_ok(5376, 14336))
        q = fastlinear.Fp8Linear.from_linear(nn.Linear(30, 7))
        self.assertEqual(q(torch.randn(3, 30, dtype=torch.bfloat16)).shape, (3, 7))

    def test_a_layer_without_bias(self) -> None:
        lin = nn.Linear(64, 64, bias=False)
        q = fastlinear.Fp8Linear.from_linear(lin)
        x = torch.randn(4, 64)
        cos, _ = close(q(x.to(torch.bfloat16)), lin(x))
        self.assertGreaterEqual(cos, 0.999)

    def test_merge_lora_equals_runtime_lora(self) -> None:
        lin = nn.Linear(128, 64)
        down, up, scale = torch.randn(8, 128) * 0.1, torch.randn(64, 8) * 0.1, 0.5
        x = torch.randn(16, 128)
        runtime = lin(x) + scale * (x @ down.t() @ up.t())
        q = fastlinear.Fp8Linear.from_linear(lin)
        fastlinear.merge_lora(q, down, up, scale)
        cos, rel = close(q(x.to(torch.bfloat16)), runtime)
        self.assertGreaterEqual(cos, 0.999)
        self.assertLessEqual(rel, 0.05)

    def test_native_is_false_on_a_cpu_only_torch(self) -> None:
        if torch.cuda.is_available():
            self.skipTest("this PC has CUDA")
        self.assertFalse(fastlinear.native("fp8"))


class LoadTest(unittest.TestCase):
    def setUp(self) -> None:
        self.dir = Path(tempfile.mkdtemp(prefix="ovs fp8 파일 "))
        self.addCleanup(shutil.rmtree, self.dir, True)

    def test_load_fp8_reads_weight_scale_layout_memory_mapped(self) -> None:
        from safetensors.torch import save_file

        torch.manual_seed(0)
        w = torch.randn(32, 64)
        per_tensor = w.abs().max() / 448.0
        save_file(
            {
                "blocks.0.to_q.weight": (w / per_tensor).to(torch.float8_e4m3fn),
                "blocks.0.to_q.weight_scale": per_tensor.reshape(()),
                "blocks.0.to_q.bias": torch.zeros(32),
                "blocks.0.norm.weight": torch.ones(64),  # not fp8: not a fast layer
            },
            str(self.dir / "model.safetensors"),
        )
        found = fastlinear.load_fp8(str(self.dir / "model.safetensors"))
        self.assertEqual(set(found), {"blocks.0.to_q"})
        weight, scale, bias = found["blocks.0.to_q"]
        layer = fastlinear.Fp8Linear(weight, scale, bias)
        x = torch.randn(4, 64)
        cos, _ = close(layer(x.to(torch.bfloat16)), x @ w.t())
        self.assertGreaterEqual(cos, 0.999)

    def test_our_own_scale_name_is_read_too(self) -> None:
        from safetensors.torch import save_file

        w = torch.randn(16, 32)
        scale = w.abs().amax(dim=1) / 448.0
        save_file(
            {"l.weight": (w / scale[:, None]).to(torch.float8_e4m3fn), "l.scale": scale},
            str(self.dir / "m.safetensors"),
        )
        weight, got, bias = fastlinear.load_fp8(str(self.dir / "m.safetensors"))["l"]
        self.assertEqual(tuple(got.shape), (16,))
        self.assertIsNone(bias)


@unittest.skipUnless(GPU, "set OVS_GPU_TESTS=1 on a PC with an idle NVIDIA GPU")
class GpuTest(unittest.TestCase):
    def test_fp8_native_matches_bf16_within_tolerance(self) -> None:
        if not fastlinear.native("fp8"):
            self.skipTest("this card has no fp8 multiply")
        torch.manual_seed(0)
        lin = nn.Linear(5376, 14336).cuda().to(torch.bfloat16)
        x = torch.randn(512, 5376, device="cuda", dtype=torch.bfloat16)
        q = fastlinear.Fp8Linear.from_linear(lin)
        cos, rel = close(q(x), lin(x))
        self.assertGreaterEqual(cos, 0.999)
        self.assertLessEqual(rel, 0.05)
        self.assertTrue(q.last_fast, "it multiplied in fp8")


if __name__ == "__main__":
    unittest.main()
