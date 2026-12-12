"""Text → image for any diffusers text-to-image repository (AutoPipelineForText2Image, else DiffusionPipeline)."""

from __future__ import annotations

import random

from ovs_engine.runners import loading_args
from ovs_engine.util import device, step_callback

SIZES = {"16:9": (1344, 768), "9:16": (768, 1344), "1:1": (1024, 1024)}


def _pipe(model: dict, report):
    import torch
    from diffusers import AutoPipelineForText2Image, DiffusionPipeline

    args = loading_args(model)
    dtype = torch.bfloat16 if torch.cuda.is_available() and torch.cuda.is_bf16_supported() else torch.float16
    try:
        pipe = AutoPipelineForText2Image.from_pretrained(model["repo"], torch_dtype=dtype, **args)
    except (ValueError, KeyError):
        pipe = DiffusionPipeline.from_pretrained(model["repo"], torch_dtype=dtype, **args)
    dev = device()
    free = torch.cuda.mem_get_info()[0] / 2**30 if dev == "cuda" else 0
    size = sum(p.numel() * p.element_size() for c in pipe.components.values() if hasattr(c, "parameters") for p in c.parameters()) / 2**30
    if dev == "cuda" and free < size * 1.2:
        report.message("Not enough GPU memory for all of it: part runs from system memory (slower).")
        pipe.enable_model_cpu_offload()
    else:
        pipe.to(dev)
    return pipe


def generate(model: dict, inputs: dict, out, report) -> dict:
    import torch

    report.message("Loading the model…")
    pipe = _pipe(model, report)
    report.progress(0.1)
    w, h = SIZES.get(inputs.get("aspect", "16:9"), SIZES["16:9"])
    steps = int(inputs.get("steps", 25))
    seed = inputs.get("seed")
    seed = int(seed) if seed is not None else random.randrange(2**31)
    image = pipe(
        prompt=inputs["prompt"],
        width=w,
        height=h,
        num_inference_steps=steps,
        generator=torch.Generator(device()).manual_seed(seed),
        callback_on_step_end=step_callback(report, steps),
    ).images[0]
    image.save(out / "image.png")
    report.progress(1.0)
    return {"kind": "image", "files": ["image.png"], "seed": seed}


def smoke(model: dict, out, report) -> dict:
    import torch

    pipe = _pipe(model, report)
    pipe(prompt="a red circle", width=256, height=256, num_inference_steps=1, generator=torch.Generator(device()).manual_seed(0)).images[0].save(out / "smoke.png")
    return {"ok": True}
