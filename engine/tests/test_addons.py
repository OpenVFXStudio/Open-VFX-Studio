"""LoRAs, ControlNets and IP-Adapters around one run (ovs_engine.addons) with fake pipelines: no torch weights."""

from __future__ import annotations

import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock

from ovs_engine import addons
from ovs_engine.families import Cancelled


def fake_torch(version: str = "2.6.0+cu128") -> types.ModuleType:
    t = types.ModuleType("torch")
    t.__version__ = version
    t.bfloat16 = "bfloat16"
    return t


class Report:
    def __init__(self) -> None:
        self.messages: list[str] = []
        self.controlnets: dict = {}

    def check(self) -> None:
        pass

    def message(self, text: str) -> None:
        self.messages.append(text)


class Part:
    """A shared component (or a ControlNet): anything that moves or casts it (`.to`, as `from_pipe` does) is a bug."""

    def to(self, *args, **kwargs):
        raise AssertionError(f".to({args}, {kwargs}) on a shared module")


class Base:
    """A diffusers pipeline's add-on surface, recording each call."""

    def __init__(self, fail_on: str | None = None) -> None:
        self.components = {"vae": Part(), "transformer": Part(), "text_encoder": Part()}
        self.log: list[tuple] = []
        self.adapters: list[str] = []
        self.fail_on = fail_on

    def load_lora_weights(self, path, weight_name=None, adapter_name=None, use_safetensors=None):
        assert use_safetensors is True, "a LoRA is never read through pickle"
        self.log.append(("load_lora", path, weight_name, adapter_name))
        if adapter_name == self.fail_on:
            raise ValueError("size mismatch for to_q.lora_A")
        self.adapters.append(adapter_name)

    def set_adapters(self, names, adapter_weights=None):
        self.log.append(("set_adapters", list(names), list(adapter_weights)))

    def delete_adapters(self, names):
        self.log.append(("delete_adapters", list(names)))
        for n in ([names] if isinstance(names, str) else names):
            if n in self.adapters:
                self.adapters.remove(n)

    def load_ip_adapter(self, path, subfolder=None, weight_name=None, image_encoder_folder=None):
        self.log.append(("load_ip", path, subfolder, weight_name, image_encoder_folder))

    def set_ip_adapter_scale(self, scale):
        self.log.append(("ip_scale", scale))

    def unload_ip_adapter(self):
        self.log.append(("unload_ip",))

    def __call__(self, prompt=None):  # pragma: no cover - not called
        return None


class StableDiffusionXLPipeline(Base):
    pass


class FluxPipeline(Base):
    pass


class QwenImagePipeline(Base):
    pass


class OddPipeline(Base):
    pass


class ControlNetModel(Part):
    pass


class ControlNetUnionModel(Part):
    pass


class FluxControlNetModel(Part):
    pass


class QwenImageControlNetModel(Part):
    pass


class _CNPipe(Base):
    """A ControlNet pipeline built by its constructor over the base pipeline's components (never `from_pipe`)."""

    def __init__(self, vae=None, transformer=None, controlnet=None, force_zeros_for_empty_prompt=True, add_watermarker=None):
        super().__init__()
        self.vae, self.transformer, self.controlnet = vae, transformer, controlnet
        self.force_zeros_for_empty_prompt, self.add_watermarker = force_zeros_for_empty_prompt, add_watermarker


class StableDiffusionXLControlNetPipeline(_CNPipe):
    def __call__(self, prompt=None, image=None, controlnet_conditioning_scale=1.0, control_guidance_start=0.0, control_guidance_end=1.0):
        pass


class StableDiffusionXLControlNetUnionPipeline(_CNPipe):
    def __call__(self, prompt=None, control_image=None, control_mode=None, controlnet_conditioning_scale=1.0, control_guidance_start=0.0, control_guidance_end=1.0):
        pass


class FluxControlNetPipeline(_CNPipe):
    def __call__(self, prompt=None, control_image=None, control_mode=None, controlnet_conditioning_scale=1.0, control_guidance_start=0.0, control_guidance_end=1.0):
        pass


class QwenImageControlNetPipeline(_CNPipe):
    def __call__(self, prompt=None, control_image=None, controlnet_conditioning_scale=1.0):
        pass


def fake_diffusers() -> types.ModuleType:
    d = types.ModuleType("diffusers")
    for cls in (
        StableDiffusionXLControlNetPipeline,
        StableDiffusionXLControlNetUnionPipeline,
        FluxControlNetPipeline,
        QwenImageControlNetPipeline,
    ):
        setattr(d, cls.__name__, cls)
    return d


def lora(id_: str, strength: float = 1.0, weight: str | None = "pytorch_lora_weights.safetensors", name: str | None = None) -> dict:
    entry = {"id": id_, "kind": "lora", "dir": f"C:/ovs home/addons/{id_}/files", "weight": weight, "strength": strength}
    if name:
        entry["name"] = name
    return entry


def controlnet(id_: str = "cn", **more) -> dict:
    entry = {
        "id": id_,
        "kind": "controlnet",
        "dir": "C:/ovs home/addons/cn/files",
        "image": "C:/프로젝트 x/assets/pose map.png",
        "strength": 0.8,
        "start": 0.0,
        "end": 1.0,
    }
    entry.update(more)
    return entry


class AddonsTest(unittest.TestCase):
    def setUp(self) -> None:
        patch = mock.patch.dict(sys.modules, {"torch": fake_torch(), "diffusers": fake_diffusers()})
        patch.start()
        self.addCleanup(patch.stop)
        opened = mock.patch.object(addons, "_open_image", side_effect=lambda path: f"IMG({path})")
        opened.start()
        self.addCleanup(opened.stop)
        self.report = Report()

    # LoRA

    def test_loras_loaded_with_weights_then_removed(self) -> None:
        pipe = StableDiffusionXLPipeline()
        entries = [lora("a", 0.7), lora("hf--x--b", 1.2, weight=None)]
        with addons.applied(pipe, entries, self.report, {}) as (call, extra):
            self.assertIs(call, pipe)
            self.assertEqual(extra, {})
            self.assertEqual(
                pipe.log,
                [
                    ("load_lora", "C:/ovs home/addons/a/files", "pytorch_lora_weights.safetensors", "a"),
                    ("load_lora", "C:/ovs home/addons/hf--x--b/files", None, "hf--x--b"),
                    ("set_adapters", ["a", "hf--x--b"], [0.7, 1.2]),
                ],
            )
            self.assertEqual(pipe.adapters, ["a", "hf--x--b"])
        self.assertEqual(pipe.adapters, [])
        self.assertEqual(pipe.log[-1], ("delete_adapters", ["a", "hf--x--b"]))

    def test_removed_after_failure(self) -> None:
        pipe = StableDiffusionXLPipeline()
        with self.assertRaisesRegex(RuntimeError, "pipe broke"):
            with addons.applied(pipe, [lora("a")], self.report, {}):
                raise RuntimeError("pipe broke")
        self.assertEqual(pipe.adapters, [])

    def test_removed_after_cancel(self) -> None:
        pipe = StableDiffusionXLPipeline()
        with self.assertRaises(Cancelled):
            with addons.applied(pipe, [lora("a"), lora("b")], self.report, {}):
                raise Cancelled()
        self.assertEqual(pipe.adapters, [])

    def test_cancel_with_a_lora_and_an_ip_adapter_takes_both_off(self) -> None:
        # Review focus 2: a cancel while a LoRA and an IP-Adapter are both applied leaves the cached pipeline as it was.
        pipe = StableDiffusionXLPipeline()
        ip = {"id": "ip", "kind": "ipadapter", "dir": "d", "weight": "w.safetensors", "image": "i.png", "strength": 0.5}
        with self.assertRaises(Cancelled):
            with addons.applied(pipe, [lora("a"), ip], self.report, {}):
                self.assertEqual(pipe.adapters, ["a"])
                self.assertIn("load_ip", [c[0] for c in pipe.log])
                raise Cancelled()
        self.assertEqual(pipe.adapters, [])
        ops = [c[0] for c in pipe.log]
        self.assertIn("delete_adapters", ops)
        self.assertIn("unload_ip", ops)
        self.assertGreater(ops.index("unload_ip"), ops.index("load_ip"))
        self.assertGreater(ops.index("delete_adapters"), ops.index("set_adapters"))

    def test_bad_lora_names_it_and_leaves_pipe_clean(self) -> None:
        pipe = StableDiffusionXLPipeline(fail_on="b")
        with self.assertRaises(RuntimeError) as caught:
            with addons.applied(pipe, [lora("a"), lora("b", name="Pixel Art XL")], self.report, {}):
                self.fail("must not run")
        self.assertEqual(str(caught.exception), "Pixel Art XL does not fit this model: size mismatch for to_q.lora_A")
        self.assertEqual(pipe.adapters, [])
        self.assertNotIn("set_adapters", [c[0] for c in pipe.log])

    # ControlNet

    def test_controlnet_pipeline_from_table(self) -> None:
        pipe, module = StableDiffusionXLPipeline(), ControlNetModel()
        with addons.applied(pipe, [controlnet()], self.report, {"cn": module}) as (call, extra):
            self.assertIsInstance(call, StableDiffusionXLControlNetPipeline)
            self.assertIs(call.controlnet, module)
            self.assertIs(call.vae, pipe.components["vae"])
            self.assertIs(call.transformer, pipe.components["transformer"])
            self.assertFalse(hasattr(call, "text_encoder"), "only what the ControlNet pipeline's constructor takes")
            self.assertEqual(
                extra,
                {
                    "image": "IMG(C:/프로젝트 x/assets/pose map.png)",
                    "controlnet_conditioning_scale": 0.8,
                    "control_guidance_start": 0.0,
                    "control_guidance_end": 1.0,
                },
            )

    def test_constructor_only_config_values_are_carried_over(self) -> None:
        # force_zeros_for_empty_prompt and the like are not components: the base pipeline's config holds them.
        pipe, module = StableDiffusionXLPipeline(), ControlNetModel()
        pipe.config = types.SimpleNamespace(force_zeros_for_empty_prompt=False, unrelated=1)
        with addons.applied(pipe, [controlnet()], self.report, {"cn": module}) as (call, extra):
            self.assertIs(call.force_zeros_for_empty_prompt, False)
            self.assertIsNone(call.add_watermarker, "a value the base config does not define keeps the class default")

    def test_table_covers_decision_14(self) -> None:
        self.assertEqual(
            addons.CONTROLNET_PIPELINES,
            {
                ("StableDiffusionXLPipeline", "ControlNetModel"): "StableDiffusionXLControlNetPipeline",
                ("StableDiffusionXLPipeline", "ControlNetUnionModel"): "StableDiffusionXLControlNetUnionPipeline",
                ("StableDiffusionPipeline", "ControlNetModel"): "StableDiffusionControlNetPipeline",
                ("FluxPipeline", "FluxControlNetModel"): "FluxControlNetPipeline",
                ("QwenImagePipeline", "QwenImageControlNetModel"): "QwenImageControlNetPipeline",
            },
        )
        with self.assertRaisesRegex(RuntimeError, "ZImagePipeline.*ZImageControlNetModel"):
            addons.controlnet_pipeline(type("ZImagePipeline", (Base,), {})(), "ZImageControlNetModel")

    def test_union_passes_control_mode_index(self) -> None:
        pipe, module = FluxPipeline(), FluxControlNetModel()
        entry = controlnet(modes=["canny", "tile", "depth"], mode="depth")
        with addons.applied(pipe, [entry], self.report, {"cn": module}) as (call, extra):
            self.assertIsInstance(call, FluxControlNetPipeline)
            self.assertEqual(extra["control_mode"], 2)
            self.assertEqual(extra["control_image"], "IMG(C:/프로젝트 x/assets/pose map.png)")

    def test_sdxl_union_class_gets_lists(self) -> None:
        pipe, module = StableDiffusionXLPipeline(), ControlNetUnionModel()
        entry = controlnet(modes=["openpose", "depth", "canny"], mode="canny")
        with addons.applied(pipe, [entry], self.report, {"cn": module}) as (call, extra):
            self.assertIsInstance(call, StableDiffusionXLControlNetUnionPipeline)
            self.assertEqual(extra["control_mode"], [2])
            self.assertEqual(extra["control_image"], ["IMG(C:/프로젝트 x/assets/pose map.png)"])

    def test_a_non_union_call_gets_no_control_mode(self) -> None:
        pipe, module = QwenImagePipeline(), QwenImageControlNetModel()
        with addons.applied(pipe, [controlnet(modes=["a", "b"], mode="b")], self.report, {"cn": module}) as (_call, extra):
            self.assertNotIn("control_mode", extra)

    def test_control_image_kwarg_name_follows_call(self) -> None:
        for pipe, module, name in (
            (StableDiffusionXLPipeline(), ControlNetModel(), "image"),
            (QwenImagePipeline(), QwenImageControlNetModel(), "control_image"),
        ):
            with addons.applied(pipe, [controlnet()], self.report, {"cn": module}) as (_call, extra):
                self.assertIn(name, extra, type(pipe).__name__)
                self.assertEqual(len({"image", "control_image"} & set(extra)), 1)

    def test_guidance_window_is_left_out_when_the_call_does_not_take_it(self) -> None:
        pipe, module = QwenImagePipeline(), QwenImageControlNetModel()
        with addons.applied(pipe, [controlnet(start=0.1, end=0.9)], self.report, {"cn": module}) as (call, extra):
            self.assertIsInstance(call, QwenImageControlNetPipeline)
            self.assertEqual(set(extra), {"control_image", "controlnet_conditioning_scale"})

    def test_unknown_pair_refused(self) -> None:
        with self.assertRaisesRegex(RuntimeError, r"OddPipeline.*ControlNetModel|ControlNetModel.*OddPipeline"):
            addons.controlnet_pipeline(OddPipeline(), "ControlNetModel")
        pipe = OddPipeline()
        with self.assertRaisesRegex(RuntimeError, "OddPipeline"):
            with addons.applied(pipe, [lora("a"), controlnet()], self.report, {"cn": ControlNetModel()}):
                self.fail("must not run")
        self.assertEqual(pipe.adapters, [], "nothing stays loaded after a refusal")

    def test_a_controlnet_needs_its_image_and_its_module(self) -> None:
        pipe = StableDiffusionXLPipeline()
        with self.assertRaisesRegex(RuntimeError, "control map image"):
            with addons.applied(pipe, [controlnet(image=None)], self.report, {"cn": ControlNetModel()}):
                pass
        with self.assertRaisesRegex(RuntimeError, "not loaded"):
            with addons.applied(pipe, [controlnet()], self.report, {}):
                pass

    def test_the_control_map_is_fitted_to_the_generation_size(self) -> None:
        # Review Focus 3: a map made from a 4:3 reference, used for a 16:9 generation, is letterboxed, not stretched.
        from PIL import Image

        made_at = Image.new("RGB", (400, 300), (255, 255, 255))
        for pipe, module, union in (
            (StableDiffusionXLPipeline(), ControlNetModel(), False),
            (StableDiffusionXLPipeline(), ControlNetUnionModel(), True),
        ):
            entry = controlnet(modes=["openpose"], mode="openpose") if union else controlnet()
            with mock.patch.object(addons, "_open_image", return_value=made_at):
                with addons.applied(pipe, [entry], self.report, {"cn": module}, size=(640, 360)) as (_call, extra):
                    img = extra["control_image"][0] if union else extra["image"]
            self.assertEqual(img.size, (640, 360))
            self.assertEqual(img.getpixel((70, 180)), (0, 0, 0), "a black bar on the left")
            self.assertEqual(img.getpixel((90, 180)), (255, 255, 255))
            self.assertEqual(img.getpixel((569, 180)), (0, 0, 0), "and on the right")

    def test_a_normal_map_is_padded_with_the_flat_normal(self) -> None:
        # Black is a steep, impossible surface in a normal map; (128, 128, 255) is "facing the camera".
        from PIL import Image

        made_at = Image.new("RGB", (400, 300), (128, 128, 255))
        flat, black = (128, 128, 255), (0, 0, 0)
        for module, entry, bars in (
            (ControlNetUnionModel(), controlnet(modes=["openpose", "normal"], mode="normal"), flat),
            (ControlNetUnionModel(), controlnet(modes=["openpose", "Normal"], mode="Normal"), flat),
            (ControlNetModel(), controlnet(controlKind="normal"), flat),
            (ControlNetUnionModel(), controlnet(modes=["depth", "normal"], mode="normal", controlKind="depth"), black),
            (ControlNetUnionModel(), controlnet(modes=["depth", "normal"], mode="depth"), black),
            (ControlNetModel(), controlnet(controlKind="pose"), black),
        ):
            with mock.patch.object(addons, "_open_image", return_value=made_at):
                with addons.applied(StableDiffusionXLPipeline(), [entry], self.report, {"cn": module}, size=(640, 360)) as (_c, extra):
                    img = extra["control_image"][0] if "control_image" in extra else extra["image"]
            self.assertEqual(img.getpixel((10, 180)), bars, entry)
            self.assertEqual(img.getpixel((320, 180)), flat)

    def test_without_a_size_the_control_map_goes_in_as_it_is(self) -> None:
        from PIL import Image

        made_at = Image.new("RGB", (400, 300))
        with mock.patch.object(addons, "_open_image", return_value=made_at):
            with addons.applied(StableDiffusionXLPipeline(), [controlnet()], self.report, {"cn": ControlNetModel()}) as (_c, extra):
                self.assertIs(extra["image"], made_at)

    def test_the_reference_picture_is_not_fitted(self) -> None:
        # An IP-Adapter's image encoder crops and scales its picture itself.
        from PIL import Image

        ref = Image.new("RGB", (400, 300))
        entry = {"id": "ip", "kind": "ipadapter", "dir": "d", "weight": "w.safetensors", "image": "i.png", "strength": 0.5}
        with mock.patch.object(addons, "_open_image", return_value=ref):
            with addons.applied(StableDiffusionXLPipeline(), [entry], self.report, {}, size=(640, 360)) as (_c, extra):
                self.assertIs(extra["ip_adapter_image"], ref)

    # IP-Adapter

    def test_ip_adapter_scale_and_unload(self) -> None:
        pipe = StableDiffusionXLPipeline()
        entry = {
            "id": "ip",
            "kind": "ipadapter",
            "dir": "C:/ovs home/addons/ip/files",
            "weight": "sdxl_models/ip-adapter_sdxl.safetensors",
            "encoder": "sdxl_models/image_encoder",
            "image": "C:/refs/ref.png",
            "strength": 0.6,
        }
        with addons.applied(pipe, [entry], self.report, {}) as (call, extra):
            self.assertIs(call, pipe)
            self.assertEqual(extra, {"ip_adapter_image": "IMG(C:/refs/ref.png)"})
            self.assertEqual(
                pipe.log,
                [
                    ("load_ip", "C:/ovs home/addons/ip/files", "sdxl_models", "ip-adapter_sdxl.safetensors", "sdxl_models/image_encoder"),
                    ("ip_scale", 0.6),
                ],
            )
        self.assertEqual(pipe.log[-1], ("unload_ip",))

    def test_ip_adapter_encoder_path_is_given_the_way_diffusers_reads_it(self) -> None:
        # With a "/" diffusers takes the encoder folder as is; without, it joins it to the subfolder: "./" keeps it at the root.
        for encoder, expected in (("sdxl_models/image_encoder", "sdxl_models/image_encoder"), ("image_encoder", "./image_encoder")):
            pipe = StableDiffusionXLPipeline()
            entry = {"id": "ip", "kind": "ipadapter", "dir": "d", "weight": "sdxl_models/w.safetensors", "encoder": encoder, "image": "i.png", "strength": 0.5}
            with addons.applied(pipe, [entry], self.report, {}):
                self.assertEqual(pipe.log[0][4], expected)

    def test_flux_takes_no_ip_adapter(self) -> None:
        pipe = FluxPipeline()
        entry = {"id": "ip", "kind": "ipadapter", "dir": "d", "weight": "w.safetensors", "image": "i.png", "strength": 0.5}
        with self.assertRaisesRegex(RuntimeError, "FLUX.*IP-Adapter"):
            with addons.applied(pipe, [lora("a"), entry], self.report, {}):
                self.fail("must not run")
        self.assertEqual(pipe.log, [], "nothing loaded")

    def test_a_union_controlnet_needs_a_listed_mode_before_anything_loads(self) -> None:
        pipe = StableDiffusionXLPipeline()
        entry = controlnet(modes=["openpose", "depth"], mode="tile")
        with self.assertRaisesRegex(RuntimeError, "needs a mode"):
            with addons.applied(pipe, [lora("a"), entry], self.report, {"cn": ControlNetUnionModel()}):
                self.fail("must not run")
        self.assertEqual(pipe.log, [])

    def test_nothing_shared_is_moved_or_cast_building_using_or_after(self) -> None:
        # `from_pipe` would call .to(float32) on every shared module and the ControlNet: Part.to fails the test if so.
        pipe, module = StableDiffusionXLPipeline(), ControlNetModel()
        with addons.applied(pipe, [lora("a"), controlnet()], self.report, {"cn": module}) as (call, extra):
            self.assertIsNot(call, pipe)
        self.assertEqual(pipe.adapters, [])

    def test_the_ip_adapters_image_encoder_is_dropped_with_it(self) -> None:
        # diffusers puts the encoder on the pipe's device outside the memory manager; unload_ip_adapter sets it to None
        # (0.43), and a pipe that kept it would hold GPU memory: it is set to None here too.
        pipe = StableDiffusionXLPipeline()
        pipe.image_encoder = object()  # the fake's unload leaves it behind
        entry = {"id": "ip", "kind": "ipadapter", "dir": "d", "weight": "w.safetensors", "image": "i.png", "strength": 0.5}
        with addons.applied(pipe, [entry], self.report, {}):
            pass
        self.assertIsNone(pipe.image_encoder)

    def test_the_ip_adapters_image_encoder_is_dropped_when_the_run_fails_or_the_load_does(self) -> None:
        entry = {"id": "ip", "kind": "ipadapter", "dir": "d", "weight": "w.safetensors", "image": "i.png", "strength": 0.5}
        pipe = StableDiffusionXLPipeline()
        pipe.image_encoder = object()
        with self.assertRaises(KeyError):
            with addons.applied(pipe, [entry], self.report, {}):
                raise KeyError("x")
        self.assertIsNone(pipe.image_encoder)
        # load_ip_adapter registered the encoder, then a later step failed (here: the scale): it must not stay.
        pipe = StableDiffusionXLPipeline()
        pipe.image_encoder = object()

        def boom(scale):
            raise RuntimeError("boom")

        pipe.set_ip_adapter_scale = boom
        with self.assertRaises(RuntimeError):
            with addons.applied(pipe, [entry], self.report, {}):
                self.fail("must not run")
        self.assertIsNone(pipe.image_encoder)
        self.assertEqual(pipe.log[-1], ("unload_ip",))

    def test_ip_adapter_is_unloaded_when_the_run_fails(self) -> None:
        pipe = StableDiffusionXLPipeline()
        entry = {"id": "ip", "kind": "ipadapter", "dir": "d", "weight": "w.safetensors", "image": "i.png", "strength": 0.5}
        with self.assertRaises(KeyError):
            with addons.applied(pipe, [entry], self.report, {}):
                raise KeyError("x")
        self.assertEqual(pipe.log[-1], ("unload_ip",))

    # No-ops and floors

    def test_no_addons_is_a_no_op(self) -> None:
        pipe = StableDiffusionXLPipeline()
        with mock.patch.dict(sys.modules, {"torch": None}):  # torch need not even import
            with addons.applied(pipe, [], self.report, {}) as (call, extra):
                self.assertIs(call, pipe)
                self.assertEqual(extra, {})
        self.assertEqual(pipe.log, [])

    def test_refuses_torch_below_2_6(self) -> None:
        pipe = StableDiffusionXLPipeline()
        for version in ("2.5.1+cu121", "1.13.0", "2.0"):
            with mock.patch.dict(sys.modules, {"torch": fake_torch(version)}):
                with self.assertRaisesRegex(RuntimeError, "torch 2.6"):
                    with addons.applied(pipe, [lora("a")], self.report, {}):
                        self.fail("must not run")
        self.assertEqual(pipe.log, [], "nothing loaded")
        for version in ("2.6.0", "2.11.0+cu128", "3.0.0"):
            with mock.patch.dict(sys.modules, {"torch": fake_torch(version)}):
                with addons.applied(pipe, [lora("a")], self.report, {}):
                    pass

    # The engine's loader

    def test_load_controlnet_uses_from_pretrained_in_bfloat16(self) -> None:
        seen = []

        class Loaded:
            @classmethod
            def from_pretrained(cls, path, **kw):
                seen.append((path, kw))
                return cls()

        sys.modules["diffusers"].ControlNetModel = Loaded
        with tempfile.TemporaryDirectory(prefix="ovs cn 테스트 ") as tmp:
            full, half = Path(tmp) / "full", Path(tmp) / "half"
            for folder, name in ((full, "diffusion_pytorch_model.safetensors"), (half, "diffusion_pytorch_model.fp16.safetensors")):
                folder.mkdir()
                (folder / "config.json").write_text("{}", encoding="utf-8")
                (folder / name).write_bytes(b"0")
            for folder in (full, half):
                module = addons.load_controlnet({"id": "cn", "dir": str(folder), "class": "ControlNetModel"})
                self.assertIsInstance(module, Loaded)
            self.assertEqual(
                seen,
                [
                    (str(full), {"torch_dtype": "bfloat16", "use_safetensors": True}),
                    (str(half), {"torch_dtype": "bfloat16", "use_safetensors": True, "variant": "fp16"}),
                ],
            )
        with self.assertRaisesRegex(RuntimeError, "NoSuchModel"):
            addons.load_controlnet({"id": "cn", "dir": "d", "class": "NoSuchModel"})
        with self.assertRaisesRegex(RuntimeError, "torch 2.6"):
            with mock.patch.dict(sys.modules, {"torch": fake_torch("2.4.0")}):
                addons.load_controlnet({"id": "cn", "dir": "d", "class": "ControlNetModel"})


if __name__ == "__main__":
    unittest.main()
