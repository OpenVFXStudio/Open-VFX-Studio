"""Finding objects by words (transformers zero-shot object detection, e.g. Grounding DINO): "trash can" → boxes.

Agents use it to pick what to keep or remove from what the user said; people use it in the VFX tab. Boxes are in
pixels of the frame looked at: [x0, y0, x1, y1]."""

from __future__ import annotations

from pathlib import Path

from ovs_engine import frames
from ovs_engine.runners import loading_args, test_image
from ovs_engine.util import device

BOX_THRESHOLD = 0.3
TEXT_THRESHOLD = 0.25


def _load(model: dict):
    from transformers import AutoModelForZeroShotObjectDetection, AutoProcessor

    args = loading_args(model)
    proc = AutoProcessor.from_pretrained(model["repo"], **args)
    net = AutoModelForZeroShotObjectDetection.from_pretrained(model["repo"], **args).to(device())
    return proc, net


def find(model: dict, image, query: str, loaded=None) -> list[dict]:
    import torch

    proc, net = loaded or _load(model)
    text = query.strip().lower()
    if not text.endswith("."):
        text += "."  # Grounding DINO reads phrases ended by a dot
    inputs = proc(images=image, text=text, return_tensors="pt").to(device())
    with torch.no_grad():
        outputs = net(**inputs)
    res = proc.post_process_grounded_object_detection(
        outputs, inputs.input_ids, threshold=BOX_THRESHOLD, text_threshold=TEXT_THRESHOLD, target_sizes=[image.size[::-1]]
    )[0]
    labels = res.get("text_labels") or res.get("labels") or []
    found = [
        {"label": str(label) or query, "box": [round(float(v), 1) for v in box.tolist()], "score": round(float(score), 3)}
        for box, score, label in zip(res["boxes"], res["scores"], labels)
    ]
    return sorted(found, key=lambda o: -o["score"])


def generate(model: dict, inputs: dict, out: Path, report) -> dict:
    from PIL import Image

    src = inputs["source"]["path"]
    frame = frames.frame_at(src, float(inputs.get("atSec", 0) or 0), out / "frame.png")
    image = Image.open(frame).convert("RGB")
    report.progress(0.2)
    report.message("Looking for it…")
    objects = find(model, image, str(inputs.get("query", "")))
    report.progress(1.0)
    return {"kind": "objects", "objects": objects, "width": image.size[0], "height": image.size[1], "frame": "frame.png"}


def smoke(model: dict, out: Path, report) -> dict:
    find(model, test_image(), "circle")
    return {"ok": True}
