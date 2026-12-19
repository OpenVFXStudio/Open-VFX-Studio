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

    def test_skips_match_a_layers_own_name_not_its_path(self) -> None:
        # FLUX's single blocks each hold a big `proj_out`: only the model's own first and last projections stay.
        m = Model()
        m.blocks[0].proj_out = nn.Linear(64, 64)
        m.blocks[0].norm_q = nn.Linear(64, 64)  # a norm's own Linear is still a norm: kept
        fastlinear.quantize(m, "fp8")
        self.assertIsInstance(m.blocks[0].proj_out, fastlinear.Fp8Linear)
        self.assertIsInstance(m.proj_out, nn.Linear)
        self.assertIsInstance(m.blocks[0].norm_q, nn.Linear)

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


class RowwiseTest(unittest.TestCase):
    """The fp8 kernel's rowwise scales: an unsupported kernel turns them off, an out-of-memory error does not."""

    def setUp(self) -> None:
        fastlinear._ROWWISE = None
        self.addCleanup(setattr, fastlinear, "_ROWWISE", None)
        w = torch.randn(32, 64)
        self.scale = w.abs().amax(dim=1) / 448.0
        self.w8 = (w / self.scale[:, None]).to(torch.float8_e4m3fn)
        self.x = torch.randn(4, 64, dtype=torch.bfloat16)

    def test_out_of_memory_is_raised_and_rowwise_stays(self) -> None:
        from unittest import mock

        with mock.patch.object(torch, "_scaled_mm", side_effect=torch.OutOfMemoryError("CUDA out of memory")):
            with self.assertRaises(torch.OutOfMemoryError):
                fastlinear._fp8_mm(self.x, self.w8, self.scale, torch.bfloat16)
        self.assertIsNot(fastlinear._ROWWISE, False)

    def test_an_unsupported_rowwise_kernel_falls_back_to_unit_scales(self) -> None:
        from unittest import mock

        calls = []

        def fake(a, b, scale_a, scale_b, out_dtype):
            calls.append(tuple(scale_a.shape))
            if scale_a.numel() > 1:
                raise RuntimeError("Invalid scaling configuration")
            return (a.float() @ b.float()).to(out_dtype)

        with mock.patch.object(torch, "_scaled_mm", side_effect=fake):
            out = fastlinear._fp8_mm(self.x, self.w8, self.scale, torch.bfloat16)
        self.assertIs(fastlinear._ROWWISE, False)
        self.assertEqual(out.shape, (4, 32))
        self.assertEqual(out.dtype, torch.bfloat16)

    def kernel_without_rowwise(self, calls: list):
        """`torch._scaled_mm` as an RTX 50 card has it under torch 2.11: one scale per side only."""

        def fake(a, b, scale_a, scale_b, out_dtype):
            if scale_a.numel() > 1 or scale_b.numel() > 1:
                raise RuntimeError("Rowwise scaling is not currently supported on your device")
            calls.append({"a": scale_a.numel(), "b": float(scale_b), "out": out_dtype})
            return ((a.float() * scale_a) @ (b.float() * scale_b)).to(out_dtype)

        return fake

    def test_without_rowwise_a_one_scale_weight_needs_nothing_after_the_kernel(self) -> None:
        # The kernel with a scale per side ran at 21.9 ms on an RTX 5090 (28600 x 5376 x 28672); the float32 output
        # then two multiplies took 37.3 ms against bf16's 43.0 (2026-12-19).
        from unittest import mock

        w = torch.randn(32, 64)
        one = w.abs().max() / 448.0
        layer = fastlinear.Fp8Linear((w / one).to(torch.float8_e4m3fn), one.reshape(()))
        calls: list = []
        with mock.patch.object(torch, "_scaled_mm", side_effect=self.kernel_without_rowwise(calls)):
            out = fastlinear._fp8_mm(self.x, layer.weight, layer.scale, torch.bfloat16, uniform=layer.uniform)
        self.assertEqual(calls[-1]["a"], 1)
        self.assertAlmostEqual(calls[-1]["b"], float(one), places=6)
        self.assertEqual(calls[-1]["out"], torch.bfloat16, "no float32 output to scale afterwards")
        cos, _ = close(out, self.x.float() @ (layer.weight.float() * one).t())
        self.assertGreaterEqual(cos, 0.999)

    def test_without_rowwise_a_per_row_weight_scales_the_output_once(self) -> None:
        from unittest import mock

        calls: list = []
        with mock.patch.object(torch, "_scaled_mm", side_effect=self.kernel_without_rowwise(calls)):
            out = fastlinear._fp8_mm(self.x, self.w8, self.scale, torch.bfloat16)
        self.assertEqual(calls[-1]["b"], 1.0)
        self.assertEqual(calls[-1]["out"], torch.bfloat16)
        cos, _ = close(out, self.x.float() @ (self.w8.float() * self.scale[:, None]).t())
        self.assertGreaterEqual(cos, 0.999)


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

    def test_fp8_layers_follow_the_files_full_precision_note(self) -> None:
        # ComfyUI's H3 fp8 file marks each FFN's fc2 {"full_precision_matrix_mult": true}: kept in fp8, multiplied in
        # bfloat16 (its input, after the activation, is what fp8 rounds worst).
        import json

        from safetensors.torch import save_file

        def note(d: dict) -> torch.Tensor:
            return torch.tensor(list(json.dumps(d).encode()), dtype=torch.uint8)

        w = torch.randn(16, 32)
        one = w.abs().max() / 448.0
        w8 = (w / one).to(torch.float8_e4m3fn)
        save_file(
            {
                "b.fc1.weight": w8, "b.fc1.weight_scale": one.reshape(()),
                "b.fc1.comfy_quant": note({"format": "float8_e4m3fn"}),
                "b.fc2.weight": w8.clone(), "b.fc2.weight_scale": one.reshape(()).clone(),
                "b.fc2.comfy_quant": note({"format": "float8_e4m3fn", "full_precision_matrix_mult": True}),
            },
            str(self.dir / "noted.safetensors"),
        )
        layers = fastlinear.fp8_layers(str(self.dir / "noted.safetensors"))
        self.assertEqual(set(layers), {"b.fc1", "b.fc2"})
        self.assertFalse(layers["b.fc1"].full_precision)
        self.assertTrue(layers["b.fc2"].full_precision)
        self.assertTrue(layers["b.fc1"].uniform)
        # an RTX 30 (int8, no fp8): the others become int8, the noted one stays fp8 multiplied in bfloat16
        from unittest import mock

        with mock.patch.object(fastlinear, "native", side_effect=lambda fmt: fmt == "int8"):
            layers = fastlinear.fp8_layers(str(self.dir / "noted.safetensors"))
        self.assertIsInstance(layers["b.fc1"], fastlinear.Int8Linear)
        self.assertIsInstance(layers["b.fc2"], fastlinear.Fp8Linear)
        self.assertTrue(layers["b.fc2"].full_precision)

    def test_a_full_precision_layer_never_takes_the_fp8_kernel(self) -> None:
        from unittest import mock

        w = torch.randn(32, 64)
        one = w.abs().max() / 448.0
        layer = fastlinear.Fp8Linear((w / one).to(torch.float8_e4m3fn), one.reshape(()), full_precision=True)
        gpu_input = mock.Mock(is_cuda=True, shape=(4, 64))
        with mock.patch.object(fastlinear, "native", return_value=True):
            self.assertFalse(layer.fast_for(gpu_input))
            layer.full_precision = False
            self.assertTrue(layer.fast_for(gpu_input))

    def test_the_older_scaled_fp8_name_scale_weight_is_read(self) -> None:
        from safetensors.torch import save_file

        torch.manual_seed(1)
        w = torch.randn(16, 32)
        per_tensor = w.abs().max() / 448.0
        save_file(
            {"l.weight": (w / per_tensor).to(torch.float8_e4m3fn), "l.scale_weight": per_tensor.reshape(1),
             "l.scale_input": torch.ones(1)},
            str(self.dir / "old.safetensors"),
        )
        found = fastlinear.load_fp8(str(self.dir / "old.safetensors"))
        self.assertEqual(set(found), {"l"})
        weight, scale, _ = found["l"]
        x = torch.randn(4, 32)
        cos, _ = close(fastlinear.Fp8Linear(weight, scale)(x.to(torch.bfloat16)), x @ w.t())
        self.assertGreaterEqual(cos, 0.999)


class Int8Test(unittest.TestCase):
    """int8 for cards that multiply int8 but not fp8 (RTX 30): made from the same fp8 or bf16 weights at load, with
    each group of 256 inputs rotated by a Hadamard matrix so a few large values do not crush the rest."""

    def setUp(self) -> None:
        torch.manual_seed(0)

    def test_hadamard_is_orthonormal(self) -> None:
        h = fastlinear.hadamard(256)
        self.assertTrue(torch.allclose(h @ h.t(), torch.eye(256), atol=1e-5))

    def test_int8_matches_bf16_on_cpu_with_outliers(self) -> None:
        lin = nn.Linear(512, 256)
        x = torch.randn(64, 512)
        x[:, 7] *= 40  # an outlier channel, as transformer activations have
        q = fastlinear.Int8Linear.from_linear(lin)
        self.assertEqual(q.group, 256)
        from unittest import mock

        with mock.patch.object(fastlinear.Int8Linear, "_int8_ok", return_value=True):  # the int8 path, on the CPU
            got = q(x.to(torch.bfloat16))
        self.assertTrue(q.last_fast)
        cos, rel = close(got, lin(x))
        self.assertGreaterEqual(cos, 0.999)
        self.assertLessEqual(rel, 0.02)  # unrotated it is about 4.5 %: the outlier crushes the other inputs

    def test_an_input_width_256_does_not_divide_is_not_rotated(self) -> None:
        lin = nn.Linear(96, 32)
        q = fastlinear.Int8Linear.from_linear(lin)
        self.assertIsNone(q.group)
        x = torch.randn(4, 96)
        cos, _ = close(q(x.to(torch.bfloat16)), lin(x))
        self.assertGreaterEqual(cos, 0.999)

    def test_merge_lora_on_int8_equals_runtime_lora(self) -> None:
        lin = nn.Linear(512, 64)
        down, up, scale = torch.randn(8, 512) * 0.1, torch.randn(64, 8) * 0.1, 0.5
        x = torch.randn(16, 512)
        runtime = lin(x) + scale * (x @ down.t() @ up.t())
        q = fastlinear.Int8Linear.from_linear(lin)
        fastlinear.merge_lora(q, down, up, scale)
        self.assertEqual(q.weight.dtype, torch.int8)
        cos, rel = close(q(x.to(torch.bfloat16)), runtime)
        self.assertGreaterEqual(cos, 0.999)
        self.assertLessEqual(rel, 0.02)

    def test_layer_takes_fp8_where_the_gpu_multiplies_fp8_else_int8(self) -> None:
        from unittest import mock

        w = torch.randn(32, 64)
        scale = w.abs().amax(dim=1) / 448.0
        w8 = (w / scale[:, None]).to(torch.float8_e4m3fn)
        with mock.patch.object(fastlinear, "native", side_effect=lambda f: f in ("fp8", "int8")):
            self.assertIsInstance(fastlinear.layer(w8, scale, None), fastlinear.Fp8Linear)
        with mock.patch.object(fastlinear, "native", side_effect=lambda f: f == "int8"):
            self.assertIsInstance(fastlinear.layer(w8, scale, None), fastlinear.Int8Linear)
        with mock.patch.object(fastlinear, "native", return_value=False):
            self.assertIsInstance(fastlinear.layer(w8, scale, None), fastlinear.Fp8Linear)

    def test_quantize_auto_takes_int8_without_fp8(self) -> None:
        from unittest import mock

        m = Model()
        with mock.patch.object(fastlinear, "native", side_effect=lambda f: f == "int8"):
            self.assertEqual(fastlinear.quantize(m, "auto"), 6)
        self.assertIsInstance(m.blocks[0].to_q, fastlinear.Int8Linear)

    def test_quantize_auto_changes_nothing_on_a_gpu_without_either(self) -> None:
        from unittest import mock

        m = Model()
        with mock.patch.object(fastlinear, "native", return_value=False):
            self.assertEqual(fastlinear.quantize(m, "auto"), 0)
        self.assertIsInstance(m.blocks[0].to_q, nn.Linear)


@unittest.skipUnless(GPU, "set OVS_GPU_TESTS=1 on a PC with an idle NVIDIA GPU")
class GpuTest(unittest.TestCase):
    def test_int8_native_matches_bf16_within_tolerance(self) -> None:
        if not fastlinear.native("int8"):
            self.skipTest("this card has no int8 multiply")
        torch.manual_seed(0)
        lin = nn.Linear(5376, 14336).cuda().to(torch.bfloat16)
        x = torch.randn(512, 5376, device="cuda", dtype=torch.bfloat16)
        q = fastlinear.Int8Linear.from_linear(lin)
        cos, rel = close(q(x), lin(x))
        self.assertGreaterEqual(cos, 0.999)
        self.assertLessEqual(rel, 0.05)
        self.assertTrue(q.last_fast, "it multiplied in int8")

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
