"""Z-Image Turbo (Tongyi-MAI, Apache-2.0): text → image in 8 denoising steps with diffusers' ZImagePipeline.

Parts (family.json): `text_encoder` (Qwen3), `transformer` (the denoiser: bf16, fp8 or GGUF) and `vae` (float32).
The scheduler and tokenizer are the recipe's shared files, loaded in `build`. `run` encodes the prompt, then denoises,
then decodes, readying each part right before it computes: a part placed "ramThenGpu" comes in for its step and goes
back to RAM after it (so the text encoder is out of the way while the transformer works), a part placed "offload"
streams its blocks to the GPU, and a "gpu" part is brought back if another part's step parked it.

Settings from the model card: 9 steps (8 denoising passes), no guidance (0), and a seed for repeatable pictures.
Source: https://huggingface.co/Tongyi-MAI/Z-Image-Turbo
"""

from __future__ import annotations

import random
from pathlib import Path

CLASSES = {
    "text_encoder": "transformers:Qwen3Model",
    "transformer": "diffusers:ZImageTransformer2DModel",
    "vae": "diffusers:AutoencoderKL",
}

SIZES = {"16:9": (1344, 768), "9:16": (768, 1344), "1:1": (1024, 1024)}
STEPS = 9  # the model card's setting: 8 denoising passes
GUIDANCE = 0.0  # Turbo runs without classifier-free guidance (the card)


def ready(report, part: str):
    """The run's `part` ready to compute: block offloading when the pick places it "offload", else on the GPU whole."""
    if report.place(part) == "offload":
        return report.offload(part)
    return report.use(part)


def done(report, part: str) -> None:
    """After `part` computed: a "ramThenGpu" part goes back to RAM."""
    if report.place(part) == "ramThenGpu":
        report.park(part)


TILE = 512  # pixels: a float32 decode of one tile fits beside a GPU-resident transformer on an 8 GB card


def _decode(vae, latents, report):
    """The VAE's decode in one pass. When the GPU is short of memory for that (a small card, where the transformer
    stays on the GPU between runs), the transformer is parked in RAM and the decode tried again (the next run brings it
    back); if that is still short, in overlapping tiles of TILE pixels, which needs a fraction of the memory."""
    import torch

    try:
        return vae.decode(latents, return_dict=False)[0]
    except torch.OutOfMemoryError:
        pass
    if report.place("transformer") != "offload":
        report.message("Decoding with the transformer parked in RAM (short of GPU memory)")
        report.park("transformer")
        torch.cuda.empty_cache()
        try:
            return vae.decode(latents, return_dict=False)[0]
        except torch.OutOfMemoryError:
            pass
    torch.cuda.empty_cache()
    report.message("Decoding in tiles (short of GPU memory)")
    saved = (vae.use_tiling, vae.tile_sample_min_size, vae.tile_latent_min_size)
    factor = 2 ** (len(vae.config.block_out_channels) - 1)
    vae.use_tiling, vae.tile_sample_min_size, vae.tile_latent_min_size = True, TILE, TILE // factor
    try:
        return vae.decode(latents, return_dict=False)[0]
    finally:
        vae.use_tiling, vae.tile_sample_min_size, vae.tile_latent_min_size = saved


def build(parts: dict, files: dict):
    from diffusers import FlowMatchEulerDiscreteScheduler, ZImagePipeline
    from transformers import Qwen2Tokenizer

    shared = files.get("shared")
    if not shared:
        raise RuntimeError("Z-Image Turbo needs the recipe's shared files (scheduler, tokenizer)")
    shared = Path(shared)
    return ZImagePipeline(
        scheduler=FlowMatchEulerDiscreteScheduler.from_pretrained(str(shared), subfolder="scheduler"),
        tokenizer=Qwen2Tokenizer.from_pretrained(str(shared / "tokenizer")),
        text_encoder=parts["text_encoder"],
        transformer=parts["transformer"],
        vae=parts["vae"],
    )


def run(pipe, inputs: dict, out: Path, report) -> dict:
    import torch

    from ovs_engine import addons
    from ovs_engine.util import device, step_callback

    dev = device()
    w, h = SIZES.get(inputs.get("aspect", "16:9"), SIZES["16:9"])
    seed = inputs.get("seed")
    seed = int(seed) if seed is not None else random.randrange(2**31)
    report.message(f"Drawing {w}×{h} (seed {seed})…")

    # LoRAs (inputs["addons"], ovs_engine.addons) are on for the encode and the denoise, and off after.
    # A ControlNet or IP-Adapter is not taken yet: ZImageControlNetModel.from_transformer shares the transformer's
    # submodules, and its pipeline decodes with a VAE this run readies by hand.
    entries = list(inputs.get("addons") or [])
    for entry in entries:
        if entry.get("kind") != "lora":
            raise RuntimeError("Z-Image Turbo takes LoRAs only for now, not a ControlNet or an IP-Adapter")
    with addons.applied(pipe, entries, report) as (call, extra), torch.no_grad():
        ready(report, "text_encoder")
        embeds, _ = pipe.encode_prompt(prompt=inputs["prompt"], device=dev, do_classifier_free_guidance=False)
        done(report, "text_encoder")
        report.progress(0.1)

        ready(report, "transformer")
        latents = call(
            prompt_embeds=embeds,
            width=w,
            height=h,
            num_inference_steps=STEPS,
            guidance_scale=GUIDANCE,
            generator=torch.Generator(dev).manual_seed(seed),
            callback_on_step_end=step_callback(report, STEPS, lo=0.1, hi=0.9),
            output_type="latent",
            **extra,
        ).images
        done(report, "transformer")

    with torch.no_grad():
        vae = ready(report, "vae")
        latents = latents.to(device=dev, dtype=vae.dtype) / vae.config.scaling_factor + vae.config.shift_factor
        decoded = _decode(vae, latents, report)
        done(report, "vae")
    image = pipe.image_processor.postprocess(decoded, output_type="pil")[0]
    name = "image.png"
    image.save(out / name)
    report.progress(1.0)
    return {"kind": "image", "files": [name], "seed": seed}
