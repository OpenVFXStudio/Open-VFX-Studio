"""Wan 2.1 text-to-video 1.3B (Apache-2.0) with diffusers' WanPipeline: 480p, 16 fps, up to 81 frames (5 s).

Frames are written as PNGs; OVS's own ffmpeg makes the MP4 (no imageio-ffmpeg, whose bundled ffmpeg is GPL)."""

from __future__ import annotations

import random

from ovs_engine.util import device, step_callback

REPO = "Wan-AI/Wan2.1-T2V-1.3B-Diffusers"
FPS = 16
SIZES = {"16:9": (832, 480), "9:16": (480, 832)}
STEPS = 40
NEGATIVE = (
    "bright colors, overexposed, static, blurred details, subtitles, style, artwork, painting, picture, still, "
    "overall gray, worst quality, low quality, JPEG compression residue, ugly, incomplete, extra fingers, poorly drawn "
    "hands, poorly drawn faces, deformed, disfigured, misshapen limbs, fused fingers, still picture, messy background, "
    "three legs, many people in the background, walking backwards"
)


def generate(inputs: dict, out, report) -> dict:
    import numpy as np
    import torch
    from diffusers import AutoencoderKLWan, WanPipeline
    from PIL import Image

    dev = device()
    report.message("Loading Wan 2.1…")
    vae = AutoencoderKLWan.from_pretrained(REPO, subfolder="vae", torch_dtype=torch.float32)
    pipe = WanPipeline.from_pretrained(REPO, vae=vae, torch_dtype=torch.bfloat16)
    pipe.to(dev)
    report.progress(0.08)
    w, h = SIZES.get(inputs.get("aspect", "16:9"), SIZES["16:9"])
    seconds = int(inputs.get("seconds", "5"))
    frames = 4 * round(seconds * FPS / 4) + 1  # Wan wants 4k+1 frames
    seed = inputs.get("seed")
    seed = int(seed) if seed is not None else random.randrange(2**31)
    report.message(f"Making {seconds} s at {w}×{h} (seed {seed})…")
    result = pipe(
        prompt=inputs["prompt"],
        negative_prompt=NEGATIVE,
        width=w,
        height=h,
        num_frames=frames,
        guidance_scale=5.0,
        num_inference_steps=STEPS,
        generator=torch.Generator(dev).manual_seed(seed),
        output_type="np",
        callback_on_step_end=step_callback(report, STEPS, 0.08, 0.92),
    ).frames[0]
    folder = out / "frames"
    folder.mkdir(exist_ok=True)
    for i, f in enumerate(result):
        Image.fromarray((np.clip(f, 0, 1) * 255).round().astype("uint8")).save(folder / f"{i:05d}.png")
    report.progress(1.0)
    return {"kind": "video", "frames": "frames/%05d.png", "fps": FPS, "seed": seed}
