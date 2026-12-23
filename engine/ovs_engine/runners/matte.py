"""Background removal (BiRefNet family, incl. models built on it): the subject kept, the background transparent.

OVS's own recipe brings the network itself (own_network). A model a person adds from Hugging Face ships its own code,
which runs only when they allowed it (remoteCode, pinned revision). Images become a transparent PNG; videos become
transparent frames (the core encodes them with alpha)."""

from __future__ import annotations

from pathlib import Path

from ovs_engine import frames
from ovs_engine.runners import loading_args, own_network, test_image
from ovs_engine.util import device

SIZE = 1024


def _load(model: dict):
    import torch

    net = own_network(model)
    if net is None:
        from transformers import AutoModelForImageSegmentation

        net = AutoModelForImageSegmentation.from_pretrained(model["repo"], **loading_args(model))
    net.to(device()).eval()
    if device() == "cuda":
        net.half()
    else:
        # Its weights may load in half precision; elsewhere the input is float32, and so must they be.
        net.float()
    return net, torch


def _alpha(net, torch, image):
    import numpy as np
    from PIL import Image

    rgb = image.convert("RGB")
    x = np.asarray(rgb.resize((SIZE, SIZE), Image.BILINEAR), dtype=np.float32) / 255.0
    x = (x - [0.485, 0.456, 0.406]) / [0.229, 0.224, 0.225]
    t = torch.from_numpy(x.transpose(2, 0, 1)).float().unsqueeze(0).to(device())
    if device() == "cuda":
        t = t.half()
    with torch.no_grad():
        out = net(t)
    pred = out[-1] if isinstance(out, (list, tuple)) else getattr(out, "logits", out)
    a = pred.sigmoid().float().cpu()[0].squeeze().numpy()
    mask = Image.fromarray((a * 255).clip(0, 255).astype("uint8"), mode="L").resize(rgb.size, Image.BILINEAR)
    cut = rgb.copy()
    cut.putalpha(mask)
    return cut


def _mask(model: dict, inputs: dict, out: Path, report) -> dict:
    """VFX: the matte as a mask (white = subject) over source seconds fromSec..toSec at `fps`, one frame per project
    frame, the same shape the SAM tracker writes."""
    from PIL import Image

    src = inputs["source"]["path"]
    fps = float(inputs["fps"])
    a, b = float(inputs["fromSec"]), float(inputs["toSec"])
    report.message("Loading the model…")
    net, torch = _load(model)
    report.progress(0.1)
    files = frames.decode_range(src, a, b, fps, out / "in", inputs["source"].get("read"))
    (out / "mask").mkdir(exist_ok=True)
    for i, f in enumerate(files):
        _alpha(net, torch, Image.open(f)).getchannel("A").save(out / "mask" / f"{i + 1:05d}.png")
        f.unlink(missing_ok=True)
        report.progress(0.1 + 0.85 * (i + 1) / max(1, len(files)))
    (out / "in").rmdir()
    return {"kind": "mask", "frames": "mask/%05d.png", "fromSec": a, "toSec": a + len(files) / fps, "fps": fps}


def generate(model: dict, inputs: dict, out: Path, report) -> dict:
    from PIL import Image

    if inputs.get("output") == "mask":
        return _mask(model, inputs, out, report)
    src = inputs["source"]["path"]
    report.message("Loading the model…")
    net, torch = _load(model)
    report.progress(0.1)
    if frames.is_image(src):
        _alpha(net, torch, Image.open(src)).save(out / "cutout.png")
        report.progress(1.0)
        return {"kind": "image", "files": ["cutout.png"]}
    report.message("Reading the video…")
    files, fps = frames.decode(src, out / "in")
    (out / "frames").mkdir(exist_ok=True)
    for i, f in enumerate(files):
        _alpha(net, torch, Image.open(f)).save(out / "frames" / f.name)
        f.unlink(missing_ok=True)
        report.progress(0.1 + 0.85 * (i + 1) / max(1, len(files)))
    (out / "in").rmdir()
    return {"kind": "video", "frames": "frames/%05d.png", "fps": fps, "alpha": True}


def smoke(model: dict, out: Path, report) -> dict:
    net, torch = _load(model)
    cut = _alpha(net, torch, test_image())
    if cut.getchannel("A").getextrema()[1] == 0:
        raise RuntimeError("the model kept nothing of the test picture")
    return {"ok": True}
