"""Masks with SAM / SAM 2.x (transformers): an object picked by points or a box becomes a white-on-black mask.

Two uses:
- one frame (the Generate form, and the picking session): `box`/`points` as text, the frame at `atSec`;
- tracking (VFX): with `fromSec`/`toSec`/`fps`, SAM 2's video model follows the object picked on the frame at `atSec`
  through source seconds fromSec..toSec and writes one mask frame per project frame (`mask/%05d.png`).
  Hints come in source pixels: `box: [x0, y0, x1, y1]`, `points: [{x, y, keep}]`."""

from __future__ import annotations

from pathlib import Path

from ovs_engine import frames
from ovs_engine.runners import loading_args, test_image
from ovs_engine.util import device


def _parse_box(text: str | None, w: int, h: int):
    if not text:
        return None
    x, y, bw, bh = [float(v) for v in str(text).replace(" ", "").split(",")]
    return [x * w, y * h, (x + bw) * w, (y + bh) * h]


def _parse_points(text: str | None, w: int, h: int):
    if not text:
        return None
    pts = []
    for pair in str(text).replace(" ", "").split(";"):
        if pair:
            x, y = [float(v) for v in pair.split(",")]
            pts.append([x * w, y * h])
    return pts or None


TRACK_SIZE = 1024


def _hints(inputs: dict):
    """Box and points (with keep/leave-out labels) in source pixels, from the tracking inputs."""
    box = inputs.get("box")
    pts = inputs.get("points") or []
    points = [[float(p["x"]), float(p["y"])] for p in pts] or None
    labels = [1 if p.get("keep", True) else 0 for p in pts] or None
    return (list(map(float, box)) if box else None), points, labels


def _load(model: dict):
    from transformers import AutoConfig

    args = loading_args(model)
    kind = AutoConfig.from_pretrained(model["repo"], **args).model_type
    if kind.startswith("sam2"):
        from transformers import Sam2Model as Model, Sam2Processor as Processor
    else:
        from transformers import SamModel as Model, SamProcessor as Processor
    proc = Processor.from_pretrained(model["repo"], **args)
    net = Model.from_pretrained(model["repo"], **args).to(device())
    return proc, net


def mask_of(model: dict, image, box=None, points=None, labels=None, loaded=None):
    import numpy as np
    import torch
    from PIL import Image

    proc, net = loaded or _load(model)
    w, h = image.size
    if box is None and points is None:
        points = [[w / 2, h / 2]]  # no hint: the thing in the middle
    kw = {}
    if box is not None:
        kw["input_boxes"] = [[box]]
    if points is not None:
        kw["input_points"] = [[points]]
        kw["input_labels"] = [[labels or [1] * len(points)]]
    inputs = proc(images=image, return_tensors="pt", **kw).to(device())
    with torch.no_grad():
        outputs = net(**inputs, multimask_output=True)
    masks = proc.post_process_masks(outputs.pred_masks.cpu(), inputs["original_sizes"].cpu())[0]
    scores = outputs.iou_scores.cpu()[0].reshape(-1)
    flat = masks.reshape(-1, masks.shape[-2], masks.shape[-1])
    best = flat[int(scores.argmax())].numpy()
    return Image.fromarray((best > 0).astype(np.uint8) * 255, mode="L")


# Frames made ready on the graphics card at once.
AT_ONCE = 8


def session_of(proc, images: list, size: tuple[int, int], where: str, dtype):
    """A session over `images` whose frames, and what is found on each, wait in the PC's memory: on the card they took
    about 0.7 GB for every second of a clip."""
    session = proc.init_video_session(inference_device=where, video_storage_device="cpu", inference_state_device="cpu", dtype=dtype)
    session.video_width, session.video_height = size
    for i in range(0, len(images), AT_ONCE):
        ready = proc.video_processor(videos=images[i : i + AT_ONCE], device=where, return_tensors="pt").pixel_values_videos[0]
        for k, pixels in enumerate(ready):
            session.add_new_frame(pixels, i + k)
    return session


def track(model: dict, inputs: dict, out: Path, report) -> dict:
    import numpy as np
    import torch
    from PIL import Image
    from transformers import Sam2VideoModel, Sam2VideoProcessor

    src = inputs["source"]["path"]
    fps = float(inputs["fps"])
    a, b = float(inputs["fromSec"]), float(inputs["toSec"])
    report.message("Reading the clip…")
    files = frames.decode_range(src, a, b, fps, out / "in")
    if not files:
        raise RuntimeError("That part of the clip has no frames.")
    # SAM works at most TRACK_SIZE px on the long side (memory stays small for long 4K clips); masks are scaled back.
    with Image.open(files[0]) as first:
        full_w, full_h = first.size
    k = min(1.0, TRACK_SIZE / max(full_w, full_h))
    w, h = max(1, round(full_w * k)), max(1, round(full_h * k))
    images = []
    for f in files:
        with Image.open(f) as im:
            rgb = im.convert("RGB")
            images.append(rgb.resize((w, h), Image.BILINEAR) if k < 1 else rgb)
    report.progress(0.1)
    report.message("Loading the model…")
    args = loading_args(model)
    dtype = torch.bfloat16 if device() == "cuda" else torch.float32
    proc = Sam2VideoProcessor.from_pretrained(model["repo"], **args)
    net = Sam2VideoModel.from_pretrained(model["repo"], **args).to(device(), dtype=dtype)
    session = session_of(proc, images, (w, h), device(), dtype)
    at = min(len(images) - 1, max(0, round((float(inputs.get("atSec", a)) - a) * fps)))
    box, points, labels = _hints(inputs)
    if box is not None:
        box = [v * k for v in box]
    if points is not None:
        points = [[x * k, y * k] for x, y in points]
    if box is None and points is None:
        points, labels = [[w / 2, h / 2]], [1]
    kw = {}
    if box is not None:
        kw["input_boxes"] = [[box]]
    if points is not None:
        kw["input_points"] = [[points]]
        kw["input_labels"] = [[labels]]
    proc.add_inputs_to_inference_session(inference_session=session, frame_idx=at, obj_ids=1, **kw)
    report.message(f"Following it through {len(images)} frames…")
    masks: dict[int, np.ndarray] = {}
    with torch.inference_mode():
        net(inference_session=session, frame_idx=at)
        for reverse in (False, True):
            for o in net.propagate_in_video_iterator(session, start_frame_idx=at, reverse=reverse):
                m = proc.post_process_masks([o.pred_masks], original_sizes=[[h, w]], binarize=True)[0]
                masks[int(o.frame_idx)] = m.reshape(-1, h, w)[0].float().cpu().numpy() > 0
                report.progress(0.1 + 0.85 * min(1.0, len(masks) / len(images)))
    (out / "mask").mkdir(exist_ok=True)
    empty = np.zeros((h, w), dtype=bool)
    for i, f in enumerate(files):
        mask = Image.fromarray(masks.get(i, empty).astype(np.uint8) * 255, mode="L")
        if k < 1:
            mask = mask.resize((full_w, full_h), Image.BILINEAR).point(lambda v: 255 if v >= 128 else 0)
        mask.save(out / "mask" / f"{i + 1:05d}.png")
        f.unlink(missing_ok=True)
    (out / "in").rmdir()
    return {"kind": "mask", "frames": "mask/%05d.png", "fromSec": a, "toSec": a + len(images) / fps, "fps": fps}


def generate(model: dict, inputs: dict, out: Path, report) -> dict:
    from PIL import Image

    if "fromSec" in inputs:
        return track(model, inputs, out, report)
    src = inputs["source"]["path"]
    report.message("Reading the picture…")
    frame = frames.frame_at(src, float(inputs.get("atSec", 0) or 0), out / "source.png")
    image = Image.open(frame).convert("RGB")
    report.progress(0.2)
    report.message("Finding the object…")
    w, h = image.size
    mask = mask_of(model, image, _parse_box(inputs.get("box"), w, h), _parse_points(inputs.get("points"), w, h))
    mask.save(out / "mask.png")
    frame.unlink(missing_ok=True)
    report.progress(1.0)
    return {"kind": "image", "files": ["mask.png"]}


def smoke(model: dict, out: Path, report) -> dict:
    mask = mask_of(model, test_image())
    if not mask.getbbox():
        raise RuntimeError("the model found nothing in the test picture")
    return {"ok": True}
