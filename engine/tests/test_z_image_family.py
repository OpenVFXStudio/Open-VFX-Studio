"""The code of a family of the collection (Z-Image Turbo, as OVS brought it up to 0.2.1) without torch: its classes, settings, and how it readies each part."""

from __future__ import annotations

import contextlib
import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock

from ovs_engine import families

FAMILY = Path(__file__).resolve().parents[2] / "crates" / "ovs-core" / "tests" / "fixtures" / "z-image-turbo"


class FakeReport:
    def __init__(self, places: dict) -> None:
        self.places = places
        self.calls: list[tuple[str, str]] = []

    def place(self, part: str) -> str:
        return self.places.get(part, "gpu")

    def use(self, part: str) -> str:
        self.calls.append(("use", part))
        return part

    def offload(self, part: str) -> str:
        self.calls.append(("offload", part))
        return part

    def park(self, part: str) -> None:
        self.calls.append(("park", part))

    def check(self) -> None:
        pass

    def progress(self, f: float) -> None:
        pass

    def message(self, text: str) -> None:
        pass


class ZImageFamilyTest(unittest.TestCase):
    def setUp(self) -> None:
        had_torch = "torch" in sys.modules
        self.spec = families.load_family(FAMILY)
        self.addCleanup(sys.modules.pop, "ovs_family_z_image_turbo", None)
        self.assertEqual("torch" in sys.modules, had_torch, "family.py imports torch only when it runs")
        self.module = self.spec.module

    def test_classes_are_the_repositorys(self) -> None:
        self.assertEqual(
            self.module.CLASSES,
            {
                "text_encoder": "transformers:Qwen3Model",
                "transformer": "diffusers:ZImageTransformer2DModel",
                "vae": "diffusers:AutoencoderKL",
            },
        )
        self.assertEqual(set(self.module.CLASSES), set(self.spec.data["parts"]))

    def test_settings_are_the_cards(self) -> None:
        self.assertEqual(self.module.STEPS, 9)
        self.assertEqual(self.module.GUIDANCE, 0.0)
        self.assertEqual(self.module.SIZES, {"16:9": (1344, 768), "9:16": (768, 1344), "1:1": (1024, 1024)})

    def test_ready_offloads_an_offload_part_and_uses_the_others(self) -> None:
        report = FakeReport({"text_encoder": "ramThenGpu", "transformer": "offload", "vae": "gpu"})
        for part in ("text_encoder", "transformer", "vae"):
            self.module.ready(report, part)
        self.assertEqual(report.calls, [("use", "text_encoder"), ("offload", "transformer"), ("use", "vae")])

    def test_done_parks_only_a_ram_then_gpu_part(self) -> None:
        report = FakeReport({"text_encoder": "ramThenGpu", "transformer": "offload", "vae": "gpu"})
        for part in ("text_encoder", "transformer", "vae"):
            self.module.done(report, part)
        self.assertEqual(report.calls, [("park", "text_encoder")])


class OOM(RuntimeError):
    pass


class ZImagePipeline:
    """diffusers' ZImagePipeline's surface that the family and add-ons touch."""

    def __init__(self) -> None:
        self.calls: list[dict] = []
        self.adapters: list[str] = []
        self.image_processor = mock.MagicMock()
        self.vae = mock.MagicMock()

    def encode_prompt(self, prompt=None, device=None, do_classifier_free_guidance=True):
        return "EMBEDS", None

    def load_lora_weights(self, path, weight_name=None, adapter_name=None, use_safetensors=None):
        self.adapters.append(adapter_name)

    def set_adapters(self, names, adapter_weights=None):
        pass

    def delete_adapters(self, names):
        for n in names:
            self.adapters.remove(n)

    def __call__(self, **kw):
        self.calls.append({**kw, "adapters": list(self.adapters)})
        return types.SimpleNamespace(images=mock.MagicMock())


class ZImageRunTest(unittest.TestCase):
    def setUp(self) -> None:
        torch = types.ModuleType("torch")
        torch.__version__ = "2.7.0"
        torch.bfloat16 = "bfloat16"
        torch.OutOfMemoryError = OOM
        torch.no_grad = contextlib.nullcontext
        torch.cuda = types.SimpleNamespace(is_available=lambda: True, empty_cache=lambda: None)
        torch.Generator = lambda dev: types.SimpleNamespace(manual_seed=lambda seed: seed)
        diffusers = types.ModuleType("diffusers")
        patch = mock.patch.dict(sys.modules, {"torch": torch, "diffusers": diffusers})
        patch.start()
        self.addCleanup(patch.stop)
        self.addCleanup(sys.modules.pop, "ovs_family_z_image_turbo", None)
        self.module = families.load_family(FAMILY).module
        self.out = Path(tempfile.mkdtemp(prefix="ovs z 테스트 "))
        self.addCleanup(__import__("shutil").rmtree, self.out, True)

    def report(self) -> FakeReport:
        report = FakeReport({"text_encoder": "gpu", "transformer": "gpu", "vae": "gpu"})
        use = report.use
        report.use = lambda part: (use(part), mock.MagicMock())[1]  # `use("vae")` hands back the decoder
        return report

    def test_without_addons_the_pipeline_is_called_as_before(self) -> None:
        pipe = ZImagePipeline()
        result = self.module.run(pipe, {"prompt": "a cat", "seed": 3}, self.out, self.report())
        self.assertEqual(result["files"], ["image.png"])
        self.assertEqual(len(pipe.calls), 1)
        self.assertEqual(pipe.calls[0]["prompt_embeds"], "EMBEDS")
        self.assertEqual(pipe.calls[0]["adapters"], [])

    def test_a_lora_is_on_for_the_call_and_off_after(self) -> None:
        pipe = ZImagePipeline()
        lora = {"id": "style", "kind": "lora", "dir": "d", "weight": "w.safetensors", "strength": 0.8}
        self.module.run(pipe, {"prompt": "a cat", "addons": [lora]}, self.out, self.report())
        self.assertEqual(pipe.calls[0]["adapters"], ["style"])
        self.assertEqual(pipe.adapters, [])

    def test_a_controlnet_or_ip_adapter_is_refused_before_anything_loads(self) -> None:
        for kind in ("controlnet", "ipadapter"):
            pipe = ZImagePipeline()
            entries = [
                {"id": "style", "kind": "lora", "dir": "d", "weight": "w.safetensors", "strength": 1.0},
                {"id": "x", "kind": kind, "dir": "d", "image": "pose.png", "strength": 0.6},
            ]
            with self.assertRaisesRegex(RuntimeError, "LoRAs only"):
                self.module.run(pipe, {"prompt": "a cat", "addons": entries}, self.out, self.report())
            self.assertEqual((pipe.calls, pipe.adapters), ([], []), kind)


if __name__ == "__main__":
    unittest.main()
