"""Family loading rules without torch: dtype_for, the sizes the memory manager gets, loading a family from any path."""

from __future__ import annotations

import shutil
import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock

from ovs_engine import families

FAKE = Path(__file__).resolve().parent / "fake_family"


class DtypeTest(unittest.TestCase):
    def test_decoder_is_float32(self) -> None:
        part = {"role": "decoder"}
        self.assertEqual(families.dtype_for(part, {"id": "bf16", "precision": "bf16", "format": "safetensors"}), "float32")

    def test_part_precision_wins(self) -> None:
        variant = {"id": "bf16", "precision": "bf16", "format": "safetensors"}
        self.assertEqual(families.dtype_for({"role": "decoder", "precision": "fp32"}, variant), "float32")
        self.assertEqual(families.dtype_for({"role": "decoder", "precision": "bf16"}, variant), "bfloat16")
        self.assertEqual(families.dtype_for({"role": "encoder", "precision": "fp16"}, variant), "float16")
        self.assertEqual(families.dtype_for({"role": "denoiser", "precision": "fp32"}, variant), "float32")

    def test_an_unknown_part_precision_is_an_error(self) -> None:
        # A typo must not quietly load a decoder in bfloat16.
        variant = {"id": "bf16", "precision": "bf16", "format": "safetensors"}
        with self.assertRaises(ValueError) as e:
            families.dtype_for({"role": "decoder", "precision": "fp23"}, variant)
        self.assertIn("fp23", str(e.exception))

    def test_default_is_bfloat16_and_fp16_variant_is_float16(self) -> None:
        part = {"role": "denoiser"}
        self.assertEqual(families.dtype_for(part, {"precision": "bf16", "format": "safetensors"}), "bfloat16")
        self.assertEqual(families.dtype_for(part, {"precision": "fp16", "format": "safetensors"}), "float16")

    def test_gguf_computes_in_bfloat16(self) -> None:
        part = {"role": "denoiser"}
        self.assertEqual(families.dtype_for(part, {"precision": "q4", "format": "gguf"}), "bfloat16")
        self.assertEqual(families.dtype_for({"role": "encoder", "precision": "fp16"}, {"precision": "q8", "format": "gguf"}), "bfloat16")

    def test_fp8_computes_in_bfloat16(self) -> None:
        self.assertEqual(families.dtype_for({"role": "denoiser"}, {"precision": "fp8", "format": "safetensors"}), "bfloat16")


class SizeTest(unittest.TestCase):
    def test_a_float32_part_of_a_bf16_variant_is_twice_its_size(self) -> None:
        self.assertEqual(families.size_gb({"role": "decoder"}, {"precision": "bf16", "vramGb": 0.5}), 1.0)
        self.assertEqual(families.size_gb({"role": "decoder"}, {"precision": "fp16", "vramGb": 0.5}), 1.0)

    def test_other_sizes_are_the_variants(self) -> None:
        self.assertEqual(families.size_gb({"role": "denoiser"}, {"precision": "bf16", "vramGb": 6}), 6.0)
        self.assertEqual(families.size_gb({"role": "decoder"}, {"precision": "fp32", "vramGb": 1}), 1.0)
        self.assertEqual(families.size_gb({"role": "denoiser"}, {}), 0.0)


class LoadFamilyTest(unittest.TestCase):
    def test_family_loads_from_a_korean_path_with_spaces(self) -> None:
        tmp = Path(tempfile.mkdtemp(prefix="ovs families "))
        self.addCleanup(shutil.rmtree, tmp, True)
        folder = tmp / "모델 폴더 test"
        shutil.copytree(FAKE, folder)
        spec = families.load_family(folder)
        self.addCleanup(sys.modules.pop, "ovs_family_fake", None)
        self.assertEqual(spec.id, "fake")
        self.assertEqual(spec.module.CLASSES["vae"], "fake:Decoder")
        self.assertEqual(spec.variant("transformer", "q4")["format"], "gguf")

    def test_gguf_on_a_transformers_part_is_refused_before_torch(self) -> None:
        spec = families.load_family(FAKE)
        self.addCleanup(sys.modules.pop, "ovs_family_fake", None)
        spec.module.CLASSES = {"text_encoder": "transformers:Qwen3Model"}
        spec.module.load_part = None
        had_torch = "torch" in sys.modules
        with self.assertRaisesRegex(RuntimeError, "GGUF variants are supported for diffusers parts only; text_encoder is a transformers Qwen3Model"):
            families.load_part(spec, "text_encoder", {"id": "q4", "format": "gguf"}, "x.gguf", None)
        self.assertEqual("torch" in sys.modules, had_torch)

    def test_torch_loading_needs_a_class(self) -> None:
        spec = families.load_family(FAKE)
        self.addCleanup(sys.modules.pop, "ovs_family_fake", None)
        spec.module.CLASSES = {}
        spec.module.load_part = None
        with self.assertRaisesRegex(RuntimeError, "no class"):
            families.load_part(spec, "vae", {"id": "bf16"}, "x", None)


class _Model:
    """A stand-in diffusers model class: records how it was loaded and offloaded."""

    calls: list = []

    @classmethod
    def from_single_file(cls, path, **kw):
        cls.calls.append(("from_single_file", path, kw))
        return cls()

    @classmethod
    def from_pretrained(cls, path, **kw):
        cls.calls.append(("from_pretrained", path, kw))
        return cls()

    def enable_group_offload(self, **kw):
        self.calls.append(("enable_group_offload", kw))


class _Encoder:
    """A stand-in transformers model: no group offloading of its own."""


class StubbedTorchTest(unittest.TestCase):
    """The torch calls the engine makes, against stand-in torch, diffusers and accelerate modules."""

    def setUp(self) -> None:
        _Model.calls = []
        self.accelerate_calls: list = []
        torch = types.ModuleType("torch")
        torch.bfloat16, torch.float32, torch.float8_e4m3fn = "bfloat16", "float32", "float8_e4m3fn"
        torch.device = lambda name: f"device:{name}"
        diffusers = types.ModuleType("diffusers")
        diffusers.ZImageTransformer2DModel = _Model
        diffusers.GGUFQuantizationConfig = lambda **kw: ("gguf", kw)
        accelerate = types.ModuleType("accelerate")
        accelerate.cpu_offload = lambda module, **kw: self.accelerate_calls.append((module, kw)) or module
        patcher = mock.patch.dict(sys.modules, {"torch": torch, "diffusers": diffusers, "accelerate": accelerate})
        patcher.start()
        self.addCleanup(patcher.stop)
        self.spec = families.load_family(FAKE)
        self.addCleanup(sys.modules.pop, "ovs_family_fake", None)
        self.spec.module.CLASSES = {"transformer": "diffusers:ZImageTransformer2DModel"}
        self.spec.module.load_part = None
        self.tmp = Path(tempfile.mkdtemp(prefix="ovs families 공유 "))
        self.addCleanup(shutil.rmtree, self.tmp, True)

    def test_a_gguf_part_reads_its_config_from_the_shared_files(self) -> None:
        (self.tmp / "transformer").mkdir()
        (self.tmp / "transformer" / "config.json").write_text("{}", encoding="utf-8")
        variant = self.spec.variant("transformer", "q4")
        families.load_part(self.spec, "transformer", variant, "q4.gguf", None, shared=str(self.tmp))
        (what, path, kw), = _Model.calls
        self.assertEqual((what, path), ("from_single_file", "q4.gguf"))
        self.assertEqual(kw["config"], str(self.tmp))
        self.assertEqual(kw["subfolder"], "transformer")
        self.assertEqual(kw["torch_dtype"], "bfloat16")
        self.assertEqual(kw["quantization_config"], ("gguf", {"compute_dtype": "bfloat16"}))

    def test_an_fp8_unet_is_stored_in_float8_like_a_transformer(self) -> None:
        # The casting does not look at the part's name: SDXL's `unet` (a generated family's denoiser) gets it too.
        casts: list = []
        _Model.enable_layerwise_casting = lambda self, **kw: casts.append(kw)
        self.addCleanup(delattr, _Model, "enable_layerwise_casting")
        sys.modules["diffusers"].UNet2DConditionModel = _Model
        self.spec.module.CLASSES = {"unet": "diffusers:UNet2DConditionModel", "transformer": "diffusers:ZImageTransformer2DModel"}
        fp8 = {"id": "fp8", "precision": "fp8", "format": "safetensors"}
        with mock.patch.object(families, "_fast_layers", return_value=False):  # a GPU that cannot multiply fp8
            families.load_part(self.spec, "unet", fp8, "unet dir", None)
            families.load_part(self.spec, "transformer", fp8, "transformer dir", None)
            families.load_part(self.spec, "unet", {"id": "bf16", "precision": "bf16", "format": "safetensors"}, "unet dir", None)
        both = {"storage_dtype": "float8_e4m3fn", "compute_dtype": "bfloat16"}
        self.assertEqual(casts, [both, both], "the two fp8 parts, not the bf16 one")
        self.assertEqual([c[2]["torch_dtype"] for c in _Model.calls], ["bfloat16"] * 3, "loaded in bfloat16 first")

    def test_an_fp8_denoiser_multiplies_in_fp8_where_the_gpu_can(self) -> None:
        # The denoiser runs every step: on a card that multiplies fp8 its Linears become fp8 layers instead of being
        # cast to bfloat16 on every call. An encoder (run once per prompt) keeps the casting.
        casts: list = []
        _Model.enable_layerwise_casting = lambda self, **kw: casts.append(kw)
        self.addCleanup(delattr, _Model, "enable_layerwise_casting")
        sys.modules["diffusers"].T5EncoderModel = _Model
        self.spec.module.CLASSES = {"transformer": "diffusers:ZImageTransformer2DModel", "text_encoder": "diffusers:T5EncoderModel"}
        self.spec.data["parts"]["text_encoder"]["role"] = "encoder"
        fp8 = {"id": "fp8", "precision": "fp8", "format": "safetensors"}
        fast: list = []
        with mock.patch.object(families, "_fast_layers", side_effect=lambda model: fast.append(model) or True):
            families.load_part(self.spec, "transformer", fp8, "transformer dir", None)
            families.load_part(self.spec, "text_encoder", fp8, "encoder dir", None)
        self.assertEqual(len(fast), 1, "the denoiser only")
        self.assertEqual(len(casts), 1, "the encoder is still cast")

    def test_an_fp8_denoiser_is_cast_where_the_gpu_cannot_multiply_fp8(self) -> None:
        casts: list = []
        _Model.enable_layerwise_casting = lambda self, **kw: casts.append(kw)
        self.addCleanup(delattr, _Model, "enable_layerwise_casting")
        fp8 = {"id": "fp8", "precision": "fp8", "format": "safetensors"}
        with mock.patch.object(families, "_fast_layers", return_value=False):
            families.load_part(self.spec, "transformer", fp8, "transformer dir", None)
        self.assertEqual(len(casts), 1)

    def test_a_gguf_part_without_a_shared_config_lets_diffusers_find_one(self) -> None:
        variant = self.spec.variant("transformer", "q4")
        families.load_part(self.spec, "transformer", variant, "q4.gguf", None, shared=str(self.tmp))
        (_what, _path, kw), = _Model.calls
        self.assertNotIn("config", kw)

    def test_offload_groups_a_diffusers_model_block_by_block(self) -> None:
        model = _Model()
        self.assertIs(families.offload(model), model)
        self.assertEqual(
            _Model.calls,
            [
                (
                    "enable_group_offload",
                    {
                        "onload_device": "device:cuda",
                        "offload_device": "device:cpu",
                        "offload_type": "block_level",
                        "num_blocks_per_group": 1,
                    },
                )
            ],
        )

    def test_offload_hands_a_transformers_model_to_accelerate(self) -> None:
        encoder = _Encoder()
        self.assertIs(families.offload(encoder), encoder)
        self.assertEqual(self.accelerate_calls, [(encoder, {"execution_device": "device:cuda"})])


class FileBackedLoadTest(unittest.TestCase):
    """A GGUF part is read memory-mapped: the engine marks it so parking points it back at the file's pages."""

    def test_a_gguf_part_is_file_backed_and_others_are_not(self) -> None:
        import torch

        gguf = {"id": "q4", "format": "gguf", "file": "t.gguf"}
        self.assertTrue(families.file_backed(torch.nn.Linear(4, 4), gguf))
        self.assertFalse(families.file_backed(torch.nn.Linear(4, 4), {"id": "bf16", "format": "diffusers"}))
        self.assertFalse(families.file_backed(object(), gguf), "not a torch module")


if __name__ == "__main__":
    unittest.main()
