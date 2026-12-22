"""The generic diffusers family (ovs_engine.generic) without torch or diffusers: fake modules stand in for both."""

from __future__ import annotations

import contextlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock

from ovs_engine import families
from ovs_engine.families import Cancelled


# Fake torch: just what generic.py touches.


class FakeOOM(RuntimeError):
    pass


class FakeTensor:
    def __init__(self, dtype: str = "bfloat16", device: str = "cuda") -> None:
        self.dtype = dtype
        self.device = device

    def is_floating_point(self) -> bool:
        return True

    def to(self, device=None, dtype=None) -> "FakeTensor":
        return FakeTensor(dtype or self.dtype, device or self.device)


class FakeGenerator:
    def __init__(self, device: str = "cpu") -> None:
        self.device = device
        self.seed = None

    def manual_seed(self, seed: int) -> "FakeGenerator":
        self.seed = seed
        return self


def fake_torch() -> types.ModuleType:
    t = types.ModuleType("torch")
    t.__version__ = "2.7.0"
    t.bfloat16, t.float16, t.float32 = "bfloat16", "float16", "float32"
    t.Tensor = FakeTensor
    t.Generator = FakeGenerator
    t.OutOfMemoryError = FakeOOM
    t.no_grad = contextlib.nullcontext
    t.cuda = types.SimpleNamespace(empty_cache=lambda: None)
    return t


# Fake parts: a module runs its forward pre-hooks when called, as torch's nn.Module does.


class Handle:
    def __init__(self, hooks: list, hook) -> None:
        self.hooks, self.hook = hooks, hook

    def remove(self) -> None:
        if self.hook in self.hooks:
            self.hooks.remove(self.hook)


class FakeModule:
    def __init__(self, name: str, dtype: str = "bfloat16") -> None:
        self.name = name
        self.dtype = dtype
        self.device = "cpu"
        self.hooks: list = []
        self.calls = 0
        self.seen: list[str] = []  # the device of each tensor its forward got

    def register_forward_pre_hook(self, hook, *, with_kwargs: bool = False) -> Handle:
        assert with_kwargs
        self.hooks.append(hook)
        return Handle(self.hooks, hook)

    def children(self):
        return iter(())

    def __call__(self, *args, **kwargs):
        for hook in list(self.hooks):
            r = hook(self, args, kwargs)
            if r is not None:
                args, kwargs = r
        self.calls += 1
        self.seen += [a.device for a in (*args, *kwargs.values()) if isinstance(a, FakeTensor)]
        return FakeTensor(self.dtype, self.device)


class FakeVae(FakeModule):
    """A decoder whose `decode` runs its inner decoder (a child module, as in diffusers' VAEs); it is short of GPU
    memory `oom` times before it succeeds."""

    def __init__(self, dtype: str = "float32", oom: int = 0) -> None:
        super().__init__("vae", dtype)
        self.inner = FakeModule("vae.decoder", dtype)
        self.oom = oom
        self.use_tiling = False
        self.decoded: list[FakeTensor] = []
        self.tiled: list[bool] = []

    def children(self):
        return iter([self.inner])

    def enable_tiling(self) -> None:
        self.use_tiling = True

    def disable_tiling(self) -> None:
        self.use_tiling = False

    def decode(self, z, return_dict: bool = True):
        self.inner(z)
        if self.oom:
            self.oom -= 1
            raise FakeOOM("short of GPU memory")
        self.decoded.append(z)
        self.tiled.append(self.use_tiling)
        return (FakeTensor(self.dtype, self.device),)


class FakeImage:
    def __init__(self, tag: str) -> None:
        self.tag = tag

    def save(self, path) -> None:
        Path(path).write_text(self.tag, encoding="utf-8")


class FakeImagePipeline:
    """Stands in for a diffusers text-to-image pipeline (FluxPipeline's call signature, trimmed)."""

    built: list[dict] = []

    def __init__(self) -> None:
        self.calls: list[dict] = []

    @classmethod
    def from_pretrained(cls, path, **kw):
        cls.built.append({"path": path, **kw})
        pipe = cls()
        for name in ("text_encoder", "transformer", "vae"):
            setattr(pipe, name, kw.get(name))
        return pipe

    def __call__(
        self,
        prompt=None,
        height=None,
        width=None,
        num_inference_steps=28,
        generator=None,
        output_type="pil",
        callback_on_step_end=None,
    ):
        self.calls.append(
            {"prompt": prompt, "width": width, "height": height, "steps": num_inference_steps, "generator": generator}
        )
        ids = FakeTensor("int64", self.text_encoder.device)  # diffusers' Flux: ids.to(text_encoder.device)
        self.text_encoder(ids, output_hidden_states=False)
        for i in range(num_inference_steps):
            self.transformer(i)
            if callback_on_step_end is not None:
                callback_on_step_end(self, i, i, {})
        self.vae.decode(FakeTensor("bfloat16"), return_dict=False)
        return types.SimpleNamespace(images=[FakeImage(f"{width}x{height}")])


class FakeOldCallbackPipeline(FakeImagePipeline):
    """A pipeline with diffusers' older callback (PixArt-Σ): callback(step, timestep, latents) every callback_steps."""

    def __call__(self, prompt=None, height=None, width=None, num_inference_steps=28, generator=None, output_type="pil", callback=None, callback_steps=1):  # type: ignore[override]
        self.calls.append({"prompt": prompt, "width": width, "height": height, "steps": num_inference_steps})
        self.text_encoder(prompt)
        for i in range(num_inference_steps):
            self.transformer(i)
            if callback is not None and i % callback_steps == 0:
                callback(i, i, None)
        self.vae.decode(FakeTensor("bfloat16"), return_dict=False)
        return types.SimpleNamespace(images=[FakeImage(f"{width}x{height}")])


class FakeFewStepPipeline(FakeImagePipeline):
    """A pipeline whose own default is a few steps (FLUX.1-schnell's card: 4)."""

    def __call__(self, prompt=None, height=None, width=None, num_inference_steps=4, generator=None, output_type="pil", callback_on_step_end=None):  # type: ignore[override]
        return super().__call__(prompt, height, width, num_inference_steps, generator, output_type, callback_on_step_end)


class FakeVideoPipeline(FakeImagePipeline):
    """Stands in for a diffusers text-to-video pipeline (WanPipeline's call signature, trimmed)."""

    def __call__(self, prompt=None, height=480, width=832, num_frames=81, num_inference_steps=50, generator=None, output_type="np", callback_on_step_end=None):  # type: ignore[override]
        self.calls.append(
            {"prompt": prompt, "width": width, "height": height, "frames": num_frames, "steps": num_inference_steps, "output_type": output_type}
        )
        self.text_encoder(prompt)
        for i in range(num_inference_steps):
            self.transformer(i)
            if callback_on_step_end is not None:
                callback_on_step_end(self, i, i, {})
        self.vae.decode(FakeTensor("bfloat16"), return_dict=False)
        return types.SimpleNamespace(frames=[[FakeImage(f"frame {k}") for k in range(num_frames)]])


class FluxPipeline(FakeImagePipeline):
    """FluxPipeline by name (add-ons pick the ControlNet pipeline by the family pipeline's class name), with the
    LoRA loader surface, recording its calls."""

    def __init__(self) -> None:
        super().__init__()
        self.adapters: list[str] = []

    @property
    def components(self):
        return {name: getattr(self, name) for name in ("text_encoder", "transformer", "vae")}

    def load_lora_weights(self, path, weight_name=None, adapter_name=None, use_safetensors=None):
        self.adapters.append(adapter_name)

    def set_adapters(self, names, adapter_weights=None):
        self.weights = list(adapter_weights)

    def delete_adapters(self, names):
        for n in names:
            self.adapters.remove(n)


class FluxControlNetModel:
    pass


def forbid_to(*modules) -> None:
    """Anything that moves or casts a shared module (`from_pipe` does, casting to float32 in place) is a bug."""

    def to(*args, **kwargs):
        raise AssertionError(f".to({args}, {kwargs}) on a shared module")

    for module in modules:
        module.to = to


class FluxControlNetPipeline(FakeImagePipeline):
    """diffusers' FluxControlNetPipeline made `from_pipe`: the same components, a call that takes a control image."""

    made: list = []

    def __init__(self, text_encoder=None, transformer=None, vae=None, controlnet=None) -> None:
        super().__init__()
        self.text_encoder, self.transformer, self.vae, self.controlnet = text_encoder, transformer, vae, controlnet
        FluxControlNetPipeline.made.append(self)

    def __call__(self, prompt=None, height=None, width=None, num_inference_steps=28, generator=None, output_type="pil", callback_on_step_end=None, control_image=None, controlnet_conditioning_scale=1.0, control_guidance_start=0.0, control_guidance_end=1.0):  # type: ignore[override]
        self.extra = {"control_image": control_image, "scale": controlnet_conditioning_scale, "start": control_guidance_start, "end": control_guidance_end}
        return super().__call__(prompt, height, width, num_inference_steps, generator, output_type, callback_on_step_end)


def fake_diffusers() -> types.ModuleType:
    d = types.ModuleType("diffusers")
    d.FluxPipeline = FluxPipeline
    d.FluxControlNetPipeline = FluxControlNetPipeline
    d.PixArtSigmaPipeline = FakeOldCallbackPipeline
    d.WanPipeline = FakeVideoPipeline
    d.FewStepPipeline = FakeFewStepPipeline
    return d


class FakeReport:
    """engine.Report's API, recording each call. Cancelled after `cancel_after` progress reports when set."""

    def __init__(self, places: dict, cancel_after: int | None = None, modules: dict | None = None) -> None:
        self.places = places
        self.modules = modules or {}  # part → fake module: `use` puts it on the GPU, `park` back in RAM
        self.cancel_after = cancel_after
        self.calls: list[tuple[str, str]] = []
        self.progresses: list[float] = []
        self.messages: list[str] = []
        self.cancelled = False

    def check(self) -> None:
        if self.cancelled:
            raise Cancelled()

    def progress(self, f: float) -> None:
        self.check()
        self.progresses.append(f)
        if self.cancel_after is not None and len(self.progresses) >= self.cancel_after:
            self.cancelled = True

    def message(self, text: str) -> None:
        self.check()
        self.messages.append(text)

    def place(self, part: str) -> str:
        if part not in self.places:
            raise RuntimeError(f"the run has no part {part!r}")
        return self.places[part]

    def use(self, part: str) -> None:
        self.check()
        self.calls.append(("use", part))
        if part in self.modules:
            self.modules[part].device = "cuda"

    def park(self, part: str) -> None:
        self.check()
        self.calls.append(("park", part))
        if part in self.modules:
            self.modules[part].device = "cpu"

    def offload(self, part: str) -> None:
        self.check()
        self.calls.append(("offload", part))


def parts(vae: FakeVae | None = None) -> dict:
    return {
        "text_encoder": FakeModule("text_encoder"),
        "transformer": FakeModule("transformer"),
        "vae": vae or FakeVae(),
    }


ALL_GPU = {"text_encoder": "gpu", "transformer": "gpu", "vae": "gpu"}


class GenericFamilyTest(unittest.TestCase):
    def setUp(self) -> None:
        self.modules = mock.patch.dict(sys.modules, {"torch": fake_torch(), "diffusers": fake_diffusers()})
        self.modules.start()
        self.addCleanup(self.modules.stop)
        FakeImagePipeline.built = []
        self.tmp = Path(tempfile.mkdtemp(prefix="ovs generic 테스트 "))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.shared = self.tmp / "shared files"
        self.shared.mkdir()
        self.out = self.tmp / "out 100%"
        self.out.mkdir()

    def family(self, pipeline: str = "diffusers:FluxPipeline", task: str = "image"):
        from ovs_engine import generic

        return generic.family(pipeline, task)

    def built(self, pipeline: str = "diffusers:FluxPipeline", task: str = "image", vae: FakeVae | None = None):
        build, run = self.family(pipeline, task)
        return build(parts(vae), {"shared": str(self.shared)}), run

    # build

    def test_builds_the_named_pipeline_with_the_parts(self) -> None:
        build, _run = self.family()
        given = parts()
        pipe = build(given, {"shared": str(self.shared), "transformer": "elsewhere"})
        self.assertIsInstance(pipe, FakeImagePipeline)
        self.assertEqual(len(FakeImagePipeline.built), 1)
        call = FakeImagePipeline.built[0]
        self.assertEqual(call["path"], str(self.shared))
        self.assertEqual(call["torch_dtype"], "bfloat16")
        for name, part in given.items():
            self.assertIs(call[name], part, name)

    def test_build_needs_the_shared_files(self) -> None:
        build, _run = self.family()
        with self.assertRaisesRegex(RuntimeError, "shared files"):
            build(parts(), {})

    def test_a_bad_pipeline_or_task_is_refused_at_once(self) -> None:
        from ovs_engine import generic

        for ref in ("FluxPipeline", "diffusers:", ":FluxPipeline", "transformers:FluxPipeline", "my_lib:FluxPipeline"):
            with self.assertRaises(RuntimeError, msg=ref) as caught:
                generic.family(ref, "image")
            message = str(caught.exception)
            self.assertIn(repr(ref), message)
            self.assertIn("diffusers:<PipelineClass>", message)
            self.assertNotIn("part", message)
        with self.assertRaisesRegex(ValueError, "image or video"):
            generic.family("diffusers:FluxPipeline", "audio")

    def test_an_unknown_pipeline_class_says_so_when_built(self) -> None:
        build, _run = self.family("diffusers:NoSuchPipeline")
        with self.assertRaisesRegex(RuntimeError, "NoSuchPipeline"):
            build(parts(), {"shared": str(self.shared)})

    # run: image

    def test_runs_an_image(self) -> None:
        pipe, run = self.built()
        report = FakeReport(ALL_GPU)
        result = run(pipe, {"prompt": "a red circle", "aspect": "16:9", "steps": 4, "seed": 7}, self.out, report)
        self.assertEqual(result, {"kind": "image", "files": ["image.png"], "seed": 7})
        self.assertEqual((self.out / "image.png").read_text(encoding="utf-8"), "1344x768")
        call = pipe.calls[0]
        self.assertEqual((call["prompt"], call["width"], call["height"], call["steps"]), ("a red circle", 1344, 768, 4))
        self.assertEqual(call["generator"].seed, 7)
        self.assertEqual(pipe.transformer.calls, 4)
        self.assertEqual(report.progresses[-1], 1.0)
        self.assertEqual(report.progresses, sorted(report.progresses), "progress only goes forward")
        self.assertGreaterEqual(len(report.progresses), 4, "progress at each step")

    def test_a_run_without_a_seed_picks_one_and_says_it(self) -> None:
        pipe, run = self.built()
        result = run(pipe, {"prompt": "x", "steps": 1}, self.out, FakeReport(ALL_GPU))
        self.assertIsInstance(result["seed"], int)
        self.assertEqual(pipe.calls[0]["generator"].seed, result["seed"])

    def test_readies_each_part_right_before_it_computes(self) -> None:
        pipe, run = self.built()
        report = FakeReport({"text_encoder": "ramThenGpu", "transformer": "offload", "vae": "gpu"})
        run(pipe, {"prompt": "x", "steps": 3}, self.out, report)
        self.assertEqual(
            report.calls,
            [("offload", "transformer"), ("use", "text_encoder"), ("park", "text_encoder"), ("use", "vae")],
        )
        for part in ("text_encoder", "transformer", "vae"):
            self.assertEqual(getattr(pipe, part).hooks, [], f"{part}'s hooks are removed after the run")
        self.assertEqual(pipe.vae.inner.hooks, [])
        self.assertNotIn("decode", vars(pipe.vae), "the decoder's own decode is back after the run")

    def test_with_every_part_in_ram_the_decoder_comes_up_first_and_the_last_part_is_parked(self) -> None:
        # The pipeline puts its tensors where its parts are: one part on the GPU before the call keeps them there.
        pipe, run = self.built()
        report = FakeReport({"text_encoder": "ramThenGpu", "transformer": "ramThenGpu", "vae": "ramThenGpu"})
        run(pipe, {"prompt": "x", "steps": 2}, self.out, report)
        self.assertEqual(
            report.calls,
            [
                ("use", "vae"),
                ("park", "vae"),
                ("use", "text_encoder"),
                ("park", "text_encoder"),
                ("use", "transformer"),
                ("park", "transformer"),
                ("use", "vae"),
                ("park", "vae"),
            ],
        )

    def test_with_no_part_on_the_gpu_one_comes_up_before_the_call(self) -> None:
        # An offloaded transformers part (accelerate) does not make diffusers compute on the GPU: a part must be there.
        pipe, run = self.built()
        report = FakeReport({"text_encoder": "offload", "transformer": "ramThenGpu", "vae": "ramThenGpu"})
        run(pipe, {"prompt": "x", "steps": 2}, self.out, report)
        self.assertEqual(
            report.calls,
            [
                ("offload", "text_encoder"),
                ("use", "vae"),
                ("park", "vae"),
                ("use", "transformer"),
                ("park", "transformer"),
                ("use", "vae"),
                ("park", "vae"),
            ],
        )

    def test_a_gpu_part_still_waiting_in_ram_does_not_count_as_on_the_gpu(self) -> None:
        # The engine leaves "gpu" parts in RAM when a waiting encoder computes first and cannot sit beside them: a part
        # must still be on the GPU before the call, or diffusers computes on the CPU.
        pipe, run = self.built()
        report = FakeReport({"text_encoder": "ramThenGpu", "transformer": "gpu", "vae": "gpu"})
        report.on_gpu = lambda part: False
        run(pipe, {"prompt": "x", "steps": 2}, self.out, report)
        self.assertEqual(report.calls[0], ("use", "vae"))

    def test_with_every_part_offloaded_none_is_brought_up(self) -> None:
        pipe, run = self.built()
        report = FakeReport({"text_encoder": "offload", "transformer": "offload", "vae": "offload"})
        run(pipe, {"prompt": "x", "steps": 1}, self.out, report)
        self.assertEqual(report.calls, [("offload", "text_encoder"), ("offload", "transformer"), ("offload", "vae")])

    def test_without_steps_the_pipelines_own_default_is_used(self) -> None:
        pipe, run = self.built("diffusers:FewStepPipeline")
        report = FakeReport(ALL_GPU)
        run(pipe, {"prompt": "x"}, self.out, report)
        self.assertEqual(pipe.calls[0]["steps"], 4)
        self.assertEqual(pipe.transformer.calls, 4)
        self.assertIn(0.9, [round(f, 6) for f in report.progresses], "the progress maths counts the same 4 steps")

    def test_a_parts_inputs_follow_it_to_the_gpu(self) -> None:
        # The pipeline moved the ids to where the text encoder was (RAM); readying it moved it, so its inputs follow.
        pipe, run = self.built()
        modules = {p: getattr(pipe, p) for p in ("text_encoder", "transformer", "vae")}
        report = FakeReport({"text_encoder": "ramThenGpu", "transformer": "gpu", "vae": "gpu"}, modules=modules)
        run(pipe, {"prompt": "x", "steps": 1}, self.out, report)
        self.assertEqual(pipe.text_encoder.seen, ["cuda"])
        self.assertEqual(pipe.text_encoder.device, "cpu", "parked again after its use")
        self.assertEqual([z.device for z in pipe.vae.decoded], ["cuda"])

    def test_generic_run_passes_extra_kwargs(self) -> None:
        from ovs_engine import addons

        pipe, run = self.built()
        modules = {p: getattr(pipe, p) for p in ("text_encoder", "transformer", "vae")}
        report = FakeReport(ALL_GPU, modules=modules)
        report.controlnets = {"cn": FluxControlNetModel()}
        forbid_to(*modules.values(), report.controlnets["cn"])  # nothing shared is moved or cast
        entries = [
            {"id": "style", "kind": "lora", "dir": "d", "weight": "w.safetensors", "strength": 0.5},
            {"id": "cn", "kind": "controlnet", "dir": "d", "image": "pose.png", "strength": 0.7, "start": 0.1, "end": 0.8},
        ]
        made = FluxControlNetPipeline.made = []
        fitted = []

        def fit(img, w, h, fill=(0, 0, 0)):
            fitted.append((img, w, h, fill))
            return img

        with mock.patch.object(addons, "_open_image", return_value="PIC"), mock.patch.object(addons, "fit", side_effect=fit):
            result = run(pipe, {"prompt": "x", "steps": 2, "addons": entries, "width": 1344, "height": 768}, self.out, report)
        self.assertEqual(fitted, [("PIC", 1344, 768, (0, 0, 0))], "the control map is fitted to the run's size")
        self.assertEqual(result["kind"], "image")
        self.assertEqual(pipe.calls, [], "the base pipeline itself was not called: the ControlNet pipeline was")
        self.assertEqual(len(made[0].calls), 1)
        self.assertEqual(made[0].extra, {"control_image": "PIC", "scale": 0.7, "start": 0.1, "end": 0.8})
        self.assertEqual(pipe.weights, [0.5])
        self.assertEqual(pipe.adapters, [], "the LoRA is off again")
        self.assertEqual(pipe.transformer.calls, 2, "the parts' hooks and progress still work around the other pipeline")
        self.assertEqual(report.progresses[-1], 1.0)

    def test_run_without_addons_calls_the_pipeline_as_before(self) -> None:
        pipe, run = self.built()
        run(pipe, {"prompt": "x", "steps": 1, "addons": []}, self.out, FakeReport(ALL_GPU))
        self.assertEqual(len(pipe.calls), 1)

    def test_the_decoder_gets_latents_in_its_own_precision(self) -> None:
        pipe, run = self.built(vae=FakeVae(dtype="float32"))
        run(pipe, {"prompt": "x", "steps": 1}, self.out, FakeReport(ALL_GPU))
        self.assertEqual([z.dtype for z in pipe.vae.decoded], ["float32"])

    def test_a_decode_short_of_memory_parks_the_others_then_tiles(self) -> None:
        pipe, run = self.built(vae=FakeVae(oom=2))
        report = FakeReport(ALL_GPU)
        result = run(pipe, {"prompt": "x", "steps": 1}, self.out, report)
        self.assertEqual(result["kind"], "image")
        self.assertIn(("park", "transformer"), report.calls)
        self.assertIn(("park", "text_encoder"), report.calls)
        self.assertEqual(pipe.vae.tiled, [True], "the third try decodes in tiles")
        self.assertFalse(pipe.vae.use_tiling, "tiling is off again after the run")
        self.assertTrue(any("tiles" in m for m in report.messages), report.messages)

    def test_a_pipeline_with_the_older_callback_still_reports_progress(self) -> None:
        pipe, run = self.built("diffusers:PixArtSigmaPipeline")
        report = FakeReport(ALL_GPU, cancel_after=3)
        with self.assertRaises(Cancelled):
            run(pipe, {"prompt": "x", "steps": 20}, self.out, report)
        self.assertLess(pipe.transformer.calls, 20)

    # run: cancel

    def test_a_cancel_stops_between_steps(self) -> None:
        pipe, run = self.built()
        report = FakeReport(ALL_GPU, cancel_after=3)
        with self.assertRaises(Cancelled):
            run(pipe, {"prompt": "x", "steps": 20}, self.out, report)
        self.assertLess(pipe.transformer.calls, 5, "stopped within a step of the cancel")
        self.assertEqual(pipe.vae.decoded, [], "nothing decoded after the cancel")
        self.assertFalse((self.out / "image.png").exists())
        for part in ("text_encoder", "transformer", "vae"):
            self.assertEqual(getattr(pipe, part).hooks, [], f"{part}'s hooks are removed after a cancel too")
        self.assertNotIn("decode", vars(pipe.vae))

    # run: video

    def test_runs_a_video_through_ffmpeg(self) -> None:
        pipe, run = self.built("diffusers:WanPipeline", "video")
        seen: list[list[str]] = []

        def fake_run(args, **kw):
            self.assertIsInstance(args, list, "arguments as a list, never a shell string")
            seen.append(list(args))
            frames = sorted((self.out / "frames").glob("*.png"))
            self.assertEqual(len(frames), 9, "the frames are on disk while ffmpeg encodes")
            ok = "h264_nvenc" not in args  # this PC has no NVIDIA encoder: the next one is tried
            return subprocess.CompletedProcess(args, 0 if ok else 1, b"", b"" if ok else b"Unknown encoder")

        ffmpeg = str(self.tmp / "ffmpeg 도구" / "ffmpeg.exe")
        with mock.patch.dict(os.environ, {"OVS_FFMPEG": ffmpeg}), mock.patch("subprocess.run", fake_run):
            result = run(pipe, {"prompt": "a red circle", "aspect": "16:9", "frames": 9, "steps": 2, "seed": 3}, self.out, FakeReport(ALL_GPU))

        self.assertEqual(result, {"kind": "video", "files": ["video.mp4"], "seed": 3})
        call = pipe.calls[0]
        self.assertEqual((call["width"], call["height"], call["frames"], call["steps"]), (832, 480, 9, 2))
        self.assertEqual(call["output_type"], "pil")
        self.assertEqual(len(seen), 2)
        args = seen[-1]
        self.assertEqual(args[0], ffmpeg)
        self.assertEqual(args[args.index("-framerate") + 1], "16")
        self.assertEqual(args[args.index("-i") + 1], str(self.out / "frames").replace("%", "%%") + os.sep + "%05d.png")
        self.assertEqual(args[args.index("-c:v") + 1], "h264_qsv")
        self.assertEqual(args[-1], str(self.out / "video.mp4"))
        for a in seen:
            self.assertNotIn("libx264", a, "never a GPL encoder")
        self.assertFalse((self.out / "frames").exists(), "the frames are removed once encoded")

    def test_a_video_falls_back_to_mpeg4_and_says_why_when_nothing_encodes(self) -> None:
        pipe, run = self.built("diffusers:WanPipeline", "video")
        codecs: list[str] = []

        def failing(args, **kw):
            codecs.append(args[args.index("-c:v") + 1])
            return subprocess.CompletedProcess(args, 1, b"", b"broken ffmpeg")

        with mock.patch.dict(os.environ, {"OVS_FFMPEG": "ffmpeg"}), mock.patch("subprocess.run", failing):
            with self.assertRaisesRegex(RuntimeError, "broken ffmpeg"):
                run(pipe, {"prompt": "x", "frames": 9, "steps": 1}, self.out, FakeReport(ALL_GPU))
        self.assertEqual(codecs, ["h264_nvenc", "h264_qsv", "h264_amf", "h264_mf", "libopenh264", "mpeg4"])

    # sizes

    def test_aspect_sets_the_size(self) -> None:
        cases = [
            ("image", {"aspect": "1:1"}, (1024, 1024)),
            ("image", {"aspect": "16:9"}, (1344, 768)),
            ("image", {"aspect": "9:16"}, (768, 1344)),
            ("image", {}, (1024, 1024)),
            ("image", {"aspect": "4:3"}, (1024, 1024)),
            ("video", {"aspect": "16:9"}, (832, 480)),
            ("video", {"aspect": "9:16"}, (480, 832)),
            ("video", {"aspect": "1:1"}, (640, 640)),
            ("image", {"aspect": "16:9", "width": 256, "height": 256}, (256, 256)),
            ("video", {"width": 250, "height": 260}, (256, 256)),
        ]
        from ovs_engine import generic

        for task, inputs, want in cases:
            self.assertEqual(generic.size(task, inputs), want, (task, inputs))

    # the generated shim

    def test_a_generated_family_loads_through_load_family(self) -> None:
        folder = self.tmp / "families" / "hf--org--a model 모델"
        folder.mkdir(parents=True)
        (folder / "family.json").write_text(json.dumps({"id": "hf--org--a-model", "parts": {}}), encoding="utf-8")
        (folder / "family.py").write_text(
            "from ovs_engine import generic  # generated by OVS\n"
            'CLASSES = {"text_encoder": "transformers:CLIPTextModel", "transformer": "diffusers:FluxTransformer2DModel", '
            '"vae": "diffusers:AutoencoderKL"}\n'
            'build, run = generic.family("diffusers:FluxPipeline", "image")\n',
            encoding="utf-8",
        )
        spec = families.load_family(folder)
        self.addCleanup(sys.modules.pop, "ovs_family_hf__org__a_model", None)
        self.assertEqual(spec.module.CLASSES["transformer"], "diffusers:FluxTransformer2DModel")
        pipe = spec.module.build(parts(), {"shared": str(self.shared)})
        result = spec.module.run(pipe, {"prompt": "x", "steps": 1, "seed": 1}, self.out, FakeReport(ALL_GPU))
        self.assertEqual(result, {"kind": "image", "files": ["image.png"], "seed": 1})


class GenericWithoutTorchTest(unittest.TestCase):
    def test_loading_the_module_does_not_import_torch(self) -> None:
        had = "torch" in sys.modules
        from ovs_engine import generic

        generic.family("diffusers:WanPipeline", "video")
        self.assertEqual("torch" in sys.modules, had)


if __name__ == "__main__":
    unittest.main()
