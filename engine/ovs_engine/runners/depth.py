"""Depth maps (transformers depth-estimation, e.g. Depth Anything V2): near is bright, far is dark.

Two uses: `{"source": {"path"}}` (a picture or a video, for the VFX tools) → `depth.png` or frames; and a control map
(controlmap.py) `{"kind": "depth" | "normal", "image", "settings"?}` → `control.png` at the picture's size (RGB), the
normal map made from the depth (`controlmap.normal_from_depth`)."""

from __future__ import annotations

from pathlib import Path

from ovs_engine import frames
from ovs_engine.runners import loading_args, test_image
from ovs_engine.util import device


def _load(model: dict):
    from transformers import pipeline

    # safetensors only: a model whose weights are a pickle fails to load instead of being read through torch.load.
    return pipeline(
        "depth-estimation", model=model["repo"], device=device(), model_kwargs={"use_safetensors": True}, **loading_args(model)
    )


def _float_depth(found: dict, size: tuple[int, int]):
    """The model's float prediction (`predicted_depth`) at `size` as an "F" picture; the 8-bit `depth` picture when the
    pipeline gives none."""
    from PIL import Image
    import numpy as np

    pred = found.get("predicted_depth")
    if pred is None:
        return found["depth"]
    if hasattr(pred, "detach"):
        pred = pred.detach().float().cpu().numpy()
    a = np.asarray(pred, np.float32)
    a = a.reshape(a.shape[-2:])
    img = Image.fromarray(a, "F")
    return img if img.size == size else img.resize(size, Image.BILINEAR)


def control(model: dict, inputs: dict, out: Path, report) -> dict:
    from ovs_engine.runners import controlmap

    kind = inputs.get("kind")
    if kind not in ("depth", "normal"):
        raise RuntimeError(f"the depth runner makes depth and normal maps, not {kind!r}")
    image = controlmap.open_picture(inputs["image"])
    report.message("Loading the model…")
    pipe = _load(model)
    report.progress(0.3)
    found = pipe(image)
    if kind == "normal":
        # from the float prediction: the 8-bit picture steps, and each step bands the normals
        picture = controlmap.normal_from_depth(_float_depth(found, image.size))
    else:
        d = found["depth"]
        picture = (d if d.size == image.size else d.resize(image.size)).convert("RGB")
    picture.save(out / controlmap.FILE)
    report.progress(1.0)
    return {"kind": "image", "files": [controlmap.FILE]}


def generate(model: dict, inputs: dict, out: Path, report) -> dict:
    from PIL import Image

    if inputs.get("kind"):
        return control(model, inputs, out, report)
    src = inputs["source"]["path"]
    report.message("Loading the model…")
    pipe = _load(model)
    report.progress(0.1)
    if frames.is_image(src):
        pipe(Image.open(src).convert("RGB"))["depth"].save(out / "depth.png")
        report.progress(1.0)
        return {"kind": "image", "files": ["depth.png"]}
    report.message("Reading the video…")
    files, fps = frames.decode(src, out / "in")
    (out / "frames").mkdir(exist_ok=True)
    for i, f in enumerate(files):
        pipe(Image.open(f).convert("RGB"))["depth"].convert("RGB").save(out / "frames" / f.name)
        f.unlink(missing_ok=True)
        report.progress(0.1 + 0.85 * (i + 1) / max(1, len(files)))
    (out / "in").rmdir()
    return {"kind": "video", "frames": "frames/%05d.png", "fps": fps}


def smoke(model: dict, out: Path, report) -> dict:
    d = _load(model)(test_image())["depth"]
    if d.size[0] < 8:
        raise RuntimeError("the model returned no depth")
    return {"ok": True}
