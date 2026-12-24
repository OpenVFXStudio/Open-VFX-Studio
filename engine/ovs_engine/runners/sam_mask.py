"""Masks with SAM / SAM 2.x (transformers): an object picked by points or a box becomes a white-on-black mask.

Three uses:
- one frame (the Generate form, and the picking session): `box`/`points` as text, the frame at `atSec`;
- tracking (VFX): with `fromSec`/`toSec`/`fps`, SAM 2's video model follows the object picked on the frame at `atSec`
  through source seconds fromSec..toSec and writes one mask frame per project frame (`mask/%05d.png`).
  Hints come in source pixels: `box: [x0, y0, x1, y1]`, `points: [{x, y, keep}]`;
- several shots at once (Reframe): with `pictures` (a folder of 00001.jpg, 00002.jpg...) and `parts: [{from, to, at, box |
  points}]`, pictures counted from 0, one thing is followed through each part. A mask for every picture of the parts
  comes back under the picture's own number; hints are in the pixels of its pictures. The model is loaded once."""

from __future__ import annotations

import contextlib
from pathlib import Path

from ovs_engine import attention, frames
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


class Frames:
    """The pictures of a clip as the model wants them, each made ready when it is asked for: all of them ready at once
    took 6 MB a frame, and on the graphics card a clip of 10 seconds did not fit on 8 GB."""

    def __init__(self, proc, images: list, where: str, dtype):
        self.proc, self.images, self.where, self.dtype = proc, images, where, dtype

    def __len__(self) -> int:
        return len(self.images)

    def __getitem__(self, i: int):
        ready = self.proc.video_processor(videos=[self.images[i]], device=self.where, return_tensors="pt")
        return ready.pixel_values_videos[0][0].to(dtype=self.dtype)


def session_of(proc, images: list, size: tuple[int, int], where: str, dtype):
    """A session over `images`; what is found on each frame waits in the PC's memory, not on the card."""
    session = proc.init_video_session(inference_device=where, inference_state_device="cpu", dtype=dtype)
    session.video_width, session.video_height = size
    session.processed_frames = Frames(proc, images, where, dtype)
    return session


def looking_back():
    """How the model looks back at the frames before. Up to 16 of them, so the first ones each make a new size, and a
    Mac keeps the memory of every size: 24.6 GB in all on an M1 Pro, 5.0 GB in pieces, at the same speed."""
    return attention.in_pieces() if device() == "mps" else contextlib.nullcontext()


def _follow(proc, net, dtype, images: list, at: int, hint: tuple, found_so_far) -> dict:
    """The thing `hint` (box, points, labels) names on picture `at`, on every picture: its number to its mask."""
    import torch

    w, h = images[0].size
    session = session_of(proc, images, (w, h), device(), dtype)
    box, points, labels = hint
    kw = {}
    if box is not None:
        kw["input_boxes"] = [[box]]
    if points is not None:
        kw["input_points"] = [[points]]
        kw["input_labels"] = [[labels]]
    proc.add_inputs_to_inference_session(inference_session=session, frame_idx=at, obj_ids=1, **kw)
    masks = {}
    with torch.inference_mode(), looking_back():
        net(inference_session=session, frame_idx=at)
        for reverse in (False, True):
            for o in net.propagate_in_video_iterator(session, start_frame_idx=at, reverse=reverse):
                m = proc.post_process_masks([o.pred_masks], original_sizes=[[h, w]], binarize=True)[0]
                masks[int(o.frame_idx)] = m.reshape(-1, h, w)[0].float().cpu().numpy() > 0
                # Only this frame's own memory was made from it.
                for found in session.output_dict_per_obj[0].values():
                    found.get(o.frame_idx, {}).pop("high_res_masks", None)
                found_so_far(len(masks))
    return masks


# Pictures followed in one go: what is kept of each adds up in the PC's memory.
LONG = 600


def in_goes(run, first: int, end: int, at: int, hint, long: int = LONG) -> dict:
    """Follows through pictures [first, end) at most `long` at a time: `run(a, b, at, hint)` does pictures [a, b) and gives
    each one's mask. A next go starts on the last picture the thing was seen on, with the box round it there."""
    import numpy as np

    def box_of(mask):
        ys, xs = np.nonzero(mask)
        return ([float(xs.min()), float(ys.min()), float(xs.max() + 1), float(ys.max() + 1)], None, None)

    a = max(first, min(at - long // 2, end - long))
    b = min(end, a + long)
    masks = dict(run(a, b, at, hint))
    while b < end:
        seen = [i for i in range(a, b) if i in masks and masks[i].any()]
        to = min(end, seen[-1] + long) if seen else b
        if to <= b:
            break
        for i, m in run(seen[-1], to, seen[-1], box_of(masks[seen[-1]])).items():
            masks.setdefault(i, m) if i < b else masks.update({i: m})
        b = to
    while a > first:
        seen = [i for i in range(a, b) if i in masks and masks[i].any()]
        to = max(first, seen[0] + 1 - long) if seen else a
        if to >= a:
            break
        for i, m in run(to, seen[0] + 1, seen[0], box_of(masks[seen[0]])).items():
            masks.setdefault(i, m) if i >= a else masks.update({i: m})
        a = to
    return masks


def follow_parts(model: dict, inputs: dict, out: Path, report) -> dict:
    import numpy as np
    import torch
    from PIL import Image
    from transformers import Sam2VideoModel, Sam2VideoProcessor

    folder = Path(inputs["pictures"])
    parts = inputs["parts"]
    report.message("Loading the model…")
    args = loading_args(model)
    dtype = torch.bfloat16 if device() == "cuda" else torch.float32
    proc = Sam2VideoProcessor.from_pretrained(model["repo"], **args)
    net = Sam2VideoModel.from_pretrained(model["repo"], **args).to(device(), dtype=dtype)
    report.progress(0.1)
    report.message("Following…")
    (out / "mask").mkdir(parents=True, exist_ok=True)
    total = max(1, sum(int(p["to"]) - int(p["from"]) for p in parts))
    done = 0
    for p in parts:
        first, end = int(p["from"]), int(p["to"])

        def run(a: int, b: int, at: int, hint, before=done, first=first):
            images = []
            for i in range(a, b):
                with Image.open(folder / f"{i + 1:05d}.jpg") as im:
                    images.append(im.convert("RGB"))
            tick = lambda n: report.progress(0.1 + 0.88 * min(1.0, (before + max(a - first, 0) + n) / total))  # noqa: E731
            return {a + i: m for i, m in _follow(proc, net, dtype, images, at - a, hint, tick).items()}

        for i, m in in_goes(run, first, end, int(p["at"]), _hints(p)).items():
            Image.fromarray(m.astype(np.uint8) * 255, mode="L").save(out / "mask" / f"{i + 1:05d}.png")
        done += end - first
    return {"kind": "mask", "frames": "mask/%05d.png"}


def track(model: dict, inputs: dict, out: Path, report) -> dict:
    import numpy as np
    import torch
    from PIL import Image
    from transformers import Sam2VideoModel, Sam2VideoProcessor

    src = inputs["source"]["path"]
    fps = float(inputs["fps"])
    a, b = float(inputs["fromSec"]), float(inputs["toSec"])
    report.message("Reading the clip…")
    files = frames.decode_range(src, a, b, fps, out / "in", inputs["source"].get("read"))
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
    at = min(len(images) - 1, max(0, round((float(inputs.get("atSec", a)) - a) * fps)))
    box, points, labels = _hints(inputs)
    if box is not None:
        box = [v * k for v in box]
    if points is not None:
        points = [[x * k, y * k] for x, y in points]
    if box is None and points is None:
        points, labels = [[w / 2, h / 2]], [1]
    report.message(f"Following it through {len(images)} frames…")
    masks = _follow(proc, net, dtype, images, at, (box, points, labels), lambda n: report.progress(0.1 + 0.85 * min(1.0, n / len(images))))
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

    if "parts" in inputs:
        return follow_parts(model, inputs, out, report)
    if "fromSec" in inputs:
        return track(model, inputs, out, report)
    src = inputs["source"]["path"]
    report.message("Reading the picture…")
    frame = frames.frame_at(src, float(inputs.get("atSec", 0) or 0), out / "source.png", inputs["source"].get("read"))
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
