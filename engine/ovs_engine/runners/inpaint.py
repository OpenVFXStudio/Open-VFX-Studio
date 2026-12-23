"""Object removal (LaMa, its network in the recipe's adapter.py): the masked part of every frame is painted from its surroundings.

Inputs: `source` (image or video), `mask` (a mask asset: white = remove; for video, timed in source seconds from
`maskFromSec`), the source seconds `fromSec`..`toSec` at `fps`, and `dilate` (pixels the mask grows first, so no
halo is left). Frames are read the way the render reads them. LaMa works frame by frame: busy backgrounds may
flicker (named in the UI)."""

from __future__ import annotations

from pathlib import Path

from ovs_engine import frames
from ovs_engine.runners import own_network, test_image
from ovs_engine.util import device


def _load(model: dict):
    net = own_network(model)
    if net is None:
        raise RuntimeError("This recipe has no adapter.py with the model's network.")
    return net.to(device())


def grown(mask, by: int):
    """`mask` grown by `by` pixels to each side; only round its masked part, as a whole frame takes a second."""
    from PIL import ImageFilter

    box = mask.getbbox()
    if by <= 0 or box is None:
        return mask
    w, h = mask.size
    box = (max(0, box[0] - by), max(0, box[1] - by), min(w, box[2] + by), min(h, box[3] + by))
    out = mask.copy()
    out.paste(mask.crop(box).filter(ImageFilter.MaxFilter(2 * by + 1)), box)
    return out


def paint(net, image, mask, dilate: int = 8):
    """One frame: `image` RGB, `mask` L (white = remove) → RGB. The network draws the whole picture anew; only its masked
    part is taken, so the rest stays as it was."""
    import numpy as np
    import torch
    from PIL import Image

    mask = grown(mask.convert("L"), dilate)
    m = np.asarray(mask, dtype=np.float32) / 255.0
    if m.max() < 0.5:
        return image
    was = np.asarray(image.convert("RGB"))
    x = was.astype(np.float32) / 255.0
    h, w = m.shape
    ph, pw = (8 - h % 8) % 8, (8 - w % 8) % 8
    xt = torch.from_numpy(x.transpose(2, 0, 1)).unsqueeze(0)
    mt = torch.from_numpy((m > 0.5).astype(np.float32)).unsqueeze(0).unsqueeze(0)
    xt = torch.nn.functional.pad(xt, (0, pw, 0, ph), mode="reflect").to(device())
    mt = torch.nn.functional.pad(mt, (0, pw, 0, ph)).to(device())
    with torch.no_grad():
        y = net(xt, mt)[0, :, :h, :w].clamp(0, 1).cpu().numpy().transpose(1, 2, 0)
    y = (y * 255).round().astype(np.uint8)
    return Image.fromarray(np.where((m > 0.5)[..., None], y, was), mode="RGB")


def generate(model: dict, inputs: dict, out: Path, report) -> dict:
    from PIL import Image

    src = inputs["source"]["path"]
    mask_path = inputs["mask"]["path"]
    dilate = int(inputs.get("dilate", 8))
    report.message("Loading the model…")
    net = _load(model)
    report.progress(0.05)
    if frames.is_image(src):
        paint(net, Image.open(src), Image.open(mask_path), dilate).save(out / "clean.png")
        report.progress(1.0)
        return {"kind": "image", "files": ["clean.png"]}
    fps = float(inputs["fps"])
    a, b = float(inputs["fromSec"]), float(inputs["toSec"])
    mask_from = float(inputs.get("maskFromSec", 0))
    report.message("Reading the clip…")
    srcs = frames.decode_range(src, a, b, fps, out / "in", inputs["source"].get("read"))
    if frames.is_image(mask_path):
        masks = [Path(mask_path)] * len(srcs)
    else:
        masks = frames.decode_range(mask_path, a - mask_from, b - mask_from, fps, out / "mask")
    (out / "frames").mkdir(exist_ok=True)
    report.message(f"Painting it out of {len(srcs)} frames…")
    for i, f in enumerate(srcs):
        image = Image.open(f)
        mask = Image.open(masks[i]) if i < len(masks) else Image.new("L", image.size, 0)
        if mask.size != image.size:
            mask = mask.resize(image.size, Image.NEAREST)
        paint(net, image, mask, dilate).save(out / "frames" / f"{i + 1:05d}.png")
        f.unlink(missing_ok=True)
        report.progress(0.1 + 0.85 * (i + 1) / max(1, len(srcs)))
    for d in ("in", "mask"):
        for f in (out / d).glob("*.png") if (out / d).exists() else []:
            f.unlink(missing_ok=True)
        if (out / d).exists():
            (out / d).rmdir()
    return {"kind": "video", "frames": "frames/%05d.png", "fps": fps, "fromSec": a, "toSec": a + len(srcs) / fps}


def smoke(model: dict, out: Path, report) -> dict:
    from PIL import Image, ImageDraw

    image = test_image()
    mask = Image.new("L", image.size, 0)
    ImageDraw.Draw(mask).rectangle((100, 100, 150, 150), fill=255)
    if paint(_load(model), image, mask).size != image.size:
        raise RuntimeError("LaMa returned a different size")
    return {"ok": True}
