"""Poses as data (Open-VFX-Studio-dev plans/2026-12-10-model-engine-stage-2d-control-editor.md, Decision 3): OpenPose-18
joints, the OpenPose picture a ControlNet reads, and turning detectors' joints into it.

    Pose = {"width", "height", "people": [{"body": [[x, y] | None] × 18, "hands"?: [[[x, y] | None] × 21] × 2,
                                           "face"?: [[x, y] | None] × 68}]}

Coordinates are 0–1 of the picture. Body order is OpenPose-18 (BODY); a missing joint is None. Hands are [left, right]
(COCO-WholeBody's order).

- `from_coco17` (ViTPose) and `from_wholebody` (DWPose, COCO-WholeBody 133) give OpenPose-18 with the neck as the
  shoulders' midpoint.
- `render(pose, width, height)` draws the OpenPose picture: black, limbs as ellipses in the limb's colour × 0.6, joints
  as dots in full colour, hands as HSV-coloured lines with blue dots, the face as white dots; the stick width and dot
  radius are 4 px at 512 px and scale with the picture.
- `vitpose` and `dwpose` run a detector (callables or ONNX sessions, so tests can fake them) and give a Pose. DWPose's
  pre- and post-processing is numpy and PIL only (no opencv): YOLOX boxes, an affine crop per person, SimCC decoding.
"""

from __future__ import annotations

import colorsys
import math
from typing import Any, Callable, Sequence

import numpy as np

BODY = [
    "nose", "neck", "r_shoulder", "r_elbow", "r_wrist", "l_shoulder", "l_elbow", "l_wrist", "r_hip",
    "r_knee", "r_ankle", "l_hip", "l_knee", "l_ankle", "r_eye", "l_eye", "r_ear", "l_ear",
]  # fmt: skip

# OpenPose's limbs (controlnet_aux's limbSeq, made 0-based); limb i is drawn in COLORS[i].
LIMBS = [(1, 2), (1, 5), (2, 3), (3, 4), (5, 6), (6, 7), (1, 8), (8, 9), (9, 10), (1, 11), (11, 12), (12, 13),
         (1, 0), (0, 14), (14, 16), (0, 15), (15, 17)]  # fmt: skip

COLORS = [
    (255, 0, 0), (255, 85, 0), (255, 170, 0), (255, 255, 0), (170, 255, 0), (85, 255, 0), (0, 255, 0),
    (0, 255, 85), (0, 255, 170), (0, 255, 255), (0, 170, 255), (0, 85, 255), (0, 0, 255), (85, 0, 255),
    (170, 0, 255), (255, 0, 255), (255, 0, 170), (255, 0, 85),
]  # fmt: skip

HAND_EDGES = [(0, 1), (1, 2), (2, 3), (3, 4), (0, 5), (5, 6), (6, 7), (7, 8), (0, 9), (9, 10), (10, 11), (11, 12),
              (0, 13), (13, 14), (14, 15), (15, 16), (0, 17), (17, 18), (18, 19), (19, 20)]  # fmt: skip

# OpenPose-18 joint ← COCO-17 index (COCO: 0 nose, 1 l_eye, 2 r_eye, 3 l_ear, 4 r_ear, 5 l_shoulder, 6 r_shoulder,
# 7 l_elbow, 8 r_elbow, 9 l_wrist, 10 r_wrist, 11 l_hip, 12 r_hip, 13 l_knee, 14 r_knee, 15 l_ankle, 16 r_ankle).
# The neck (None here) is the shoulders' midpoint.
FROM_COCO = [0, None, 6, 8, 10, 5, 7, 9, 12, 14, 16, 11, 13, 15, 2, 1, 4, 3]

THRESHOLD = 0.3
STICK_AT_512 = 4
MARGIN = 0.02  # a detected joint this far past the picture's edge is put on the edge; one farther out is dropped

Point = list  # [x, y]


def _pt(x: float, y: float) -> Point:
    return [round(float(x), 6), round(float(y), 6)]


def from_coco17(points: Sequence[Sequence[float]], scores: Sequence[float], threshold: float = THRESHOLD) -> list:
    """OpenPose-18 body joints from COCO-17 `points` (in any unit; kept as given) and their `scores`: a joint under
    `threshold` is None, and so is the neck unless both shoulders are there."""

    def get(i: int) -> Point | None:
        if float(scores[i]) < threshold:
            return None
        return _pt(points[i][0], points[i][1])

    body: list = []
    for coco in FROM_COCO:
        if coco is None:
            ls, rs = get(5), get(6)
            body.append(_pt((ls[0] + rs[0]) / 2, (ls[1] + rs[1]) / 2) if ls and rs else None)
        else:
            body.append(get(coco))
    return body


def from_wholebody(points: Sequence[Sequence[float]], scores: Sequence[float], threshold: float = THRESHOLD, hands: bool = True, face: bool = True) -> dict:
    """One person from COCO-WholeBody's 133 joints (0–16 body, 17–22 feet, 23–90 face, 91–111 left hand, 112–132 right
    hand): body (OpenPose-18), and hands ([left, right]) and face when asked."""

    def part(lo: int, hi: int) -> list:
        return [_pt(*points[i][:2]) if float(scores[i]) >= threshold else None for i in range(lo, hi)]

    person: dict = {"body": from_coco17(points[:17], scores[:17], threshold)}
    if hands:
        person["hands"] = [part(91, 112), part(112, 133)]
    if face:
        person["face"] = part(23, 91)
    return person


def _joints(value: Any, n: int, what: str) -> list:
    if not isinstance(value, list) or len(value) != n:
        raise ValueError(f"{what} needs {n} joints (a point [x, y] or null each)")
    out: list = []
    for j in value:
        if j is None:
            out.append(None)
            continue
        if not (isinstance(j, (list, tuple)) and len(j) == 2 and all(isinstance(v, (int, float)) and not isinstance(v, bool) for v in j)):
            raise ValueError(f"a {what} joint must be [x, y] or null, not {j!r}")
        if not all(math.isfinite(float(v)) for v in j):
            raise ValueError(f"a {what} joint must be finite, not {j!r}")
        out.append([min(1.0, max(0.0, float(v))) for v in j])
    return out


def clean(pose: dict) -> dict:
    """`pose` checked (shapes, 18/21/68 joints) with every joint clamped to 0–1; a person with no joint left is dropped.
    Raises ValueError for a shape that is not a Pose."""
    if not isinstance(pose, dict) or not isinstance(pose.get("people"), list):
        raise ValueError("a pose needs people: [...]")
    width, height = pose.get("width"), pose.get("height")
    if not all(isinstance(v, int) and not isinstance(v, bool) and v > 0 for v in (width, height)):
        raise ValueError("a pose needs its picture's width and height (pixels)")
    people = []
    for person in pose["people"]:
        if not isinstance(person, dict):
            raise ValueError("each person is {body, hands?, face?}")
        p: dict = {"body": _joints(person.get("body"), 18, "body")}
        if person.get("hands") is not None:
            hands = person["hands"]
            if not isinstance(hands, list) or len(hands) != 2:
                raise ValueError("hands are [left, right]")
            p["hands"] = [_joints(h, 21, "hand") for h in hands]
        if person.get("face") is not None:
            p["face"] = _joints(person["face"], 68, "face")
        joints = p["body"] + sum(p.get("hands", []), []) + p.get("face", [])
        if any(j is not None for j in joints):
            people.append(p)
    return {"width": width, "height": height, "people": people}


def on_picture(person: dict, margin: float = MARGIN) -> dict | None:
    """A detected person (coordinates 0–1) with each joint up to `margin` outside the picture clamped onto its edge and
    any joint farther out dropped (DWPose's padded crop predicts joints off the picture); None when no joint is left.
    So the first render and a later re-render of the same joints (which `clean` clamps) agree."""

    def fix(joints: list) -> list:
        out: list = []
        for j in joints:
            if j is None or not all(-margin <= v <= 1 + margin for v in j):
                out.append(None)
            else:
                out.append([round(min(1.0, max(0.0, float(v))), 6) for v in j])
        return out

    p: dict = {"body": fix(person["body"])}
    if "hands" in person:
        p["hands"] = [fix(h) for h in person["hands"]]
    if "face" in person:
        p["face"] = fix(person["face"])
    joints = p["body"] + sum(p.get("hands", []), []) + p.get("face", [])
    return p if any(j is not None for j in joints) else None


def _ellipse(cx: float, cy: float, a: float, b: float, angle: float, steps: int = 36) -> list[tuple[float, float]]:
    ca, sa = math.cos(angle), math.sin(angle)
    pts = []
    for k in range(steps):
        t = 2 * math.pi * k / steps
        x, y = a * math.cos(t), b * math.sin(t)
        pts.append((cx + x * ca - y * sa, cy + x * sa + y * ca))
    return pts


def render(pose: dict, width: int, height: int) -> Any:
    """The OpenPose picture of `pose` at width × height (RGB, black background)."""
    from PIL import Image, ImageDraw

    img = Image.new("RGB", (int(width), int(height)))
    draw = ImageDraw.Draw(img)
    scale = min(width, height) / 512
    stick = max(1.0, STICK_AT_512 * scale)
    radius = max(1, round(STICK_AT_512 * scale))
    line = max(1, round(2 * scale))
    face_r = max(1, round(3 * scale))

    def px(j: Point) -> tuple[float, float]:
        return j[0] * width, j[1] * height

    def dot(xy: tuple[float, float], r: int, colour: tuple) -> None:
        x, y = round(xy[0]), round(xy[1])
        draw.ellipse((x - r, y - r, x + r, y + r), fill=colour)

    for person in pose.get("people", []):
        body = person.get("body") or [None] * 18
        for i, (a, b) in enumerate(LIMBS):
            if body[a] is None or body[b] is None:
                continue
            (x0, y0), (x1, y1) = px(body[a]), px(body[b])
            length = math.hypot(x1 - x0, y1 - y0)
            colour = tuple(round(c * 0.6) for c in COLORS[i])
            draw.polygon(_ellipse((x0 + x1) / 2, (y0 + y1) / 2, length / 2, stick, math.atan2(y1 - y0, x1 - x0)), fill=colour)
        for i, j in enumerate(body):
            if j is not None:
                dot(px(j), radius, COLORS[i])
        for hand in person.get("hands") or []:
            for e, (a, b) in enumerate(HAND_EDGES):
                if hand[a] is None or hand[b] is None:
                    continue
                colour = tuple(round(c * 255) for c in colorsys.hsv_to_rgb(e / len(HAND_EDGES), 1.0, 1.0))
                draw.line([px(hand[a]), px(hand[b])], fill=colour, width=line)
            for j in hand:
                if j is not None:
                    dot(px(j), radius, (0, 0, 255))
        for j in person.get("face") or []:
            if j is not None:
                dot(px(j), face_r, (255, 255, 255))
    return img


# --- ViTPose (transformers): a person detector, then COCO-17 joints per person --------------------------------------


def vitpose(
    image: Any,
    find_people: Callable[[Any], list],
    keypoints_of: Callable[[Any, list], list],
    threshold: float = THRESHOLD,
) -> dict:
    """The Pose of `image`: `find_people(image)` gives person boxes [x0, y0, x1, y1] in pixels; `keypoints_of(image,
    boxes)` gives (points, scores) per box, 17 COCO joints in pixels."""
    w, h = image.size
    boxes = [list(map(float, b)) for b in find_people(image)]
    people = []
    if boxes:
        for points, scores in keypoints_of(image, boxes):
            pts = [[float(p[0]) / w, float(p[1]) / h] for p in points]
            person = on_picture({"body": from_coco17(pts, [float(s) for s in scores], threshold)})
            if person is not None:
                people.append(person)
    return {"width": w, "height": h, "people": people}


# --- DWPose (ONNX): YOLOX-L person boxes, then RTMPose-style SimCC whole-body joints ---------------------------------

YOLOX_SIZE = (640, 640)
YOLOX_PAD = 114
POSE_SIZE = (288, 384)  # (w, h) of dw-ll_ucoco_384 when the session does not say
MEAN = np.array([123.675, 116.28, 103.53], np.float32)
STD = np.array([58.395, 57.12, 57.375], np.float32)


def yolox_input(image: Any, size: tuple[int, int] = YOLOX_SIZE) -> tuple[np.ndarray, float]:
    """YOLOX's input: the picture scaled to fit `size` (h, w), top-left, padded with 114, BGR, 0–255 float32, NCHW;
    and the scale used."""
    from PIL import Image

    h, w = size
    ratio = min(h / image.height, w / image.width)
    nw, nh = int(image.width * ratio), int(image.height * ratio)
    canvas = np.full((h, w, 3), YOLOX_PAD, np.uint8)
    canvas[:nh, :nw] = np.asarray(image.convert("RGB").resize((nw, nh), Image.BILINEAR))
    x = canvas[:, :, ::-1].transpose(2, 0, 1).astype(np.float32)  # BGR, as YOLOX was trained
    return np.ascontiguousarray(x[None]), ratio


def nms(boxes: np.ndarray, scores: np.ndarray, iou: float) -> np.ndarray:
    """Indices of the boxes kept by non-maximum suppression, best first."""
    order = np.argsort(-scores)
    x0, y0, x1, y1 = boxes.T
    area = (x1 - x0) * (y1 - y0)
    keep = []
    while order.size:
        i = order[0]
        keep.append(int(i))
        rest = order[1:]
        w = np.maximum(0, np.minimum(x1[i], x1[rest]) - np.maximum(x0[i], x0[rest]))
        h = np.maximum(0, np.minimum(y1[i], y1[rest]) - np.maximum(y0[i], y0[rest]))
        inter = w * h
        overlap = inter / np.maximum(area[i] + area[rest] - inter, 1e-9)
        order = rest[overlap <= iou]
    return np.array(keep, int)


def yolox_boxes(output: np.ndarray, ratio: float, size: tuple[int, int] = YOLOX_SIZE, nms_iou: float = 0.45, score_min: float = 0.1, keep_min: float = THRESHOLD) -> list:
    """Person boxes [x0, y0, x1, y1] in the picture's pixels from YOLOX's raw output (1, anchors, 5 + classes)."""
    pred = np.array(output, np.float32)[0].copy()
    grids, strides = [], []
    for stride in (8, 16, 32):
        hs, ws = size[0] // stride, size[1] // stride
        xv, yv = np.meshgrid(np.arange(ws), np.arange(hs))
        grids.append(np.stack((xv, yv), 2).reshape(-1, 2))
        strides.append(np.full((hs * ws, 1), stride))
    grid, stride = np.concatenate(grids), np.concatenate(strides)
    pred[:, :2] = (pred[:, :2] + grid) * stride
    pred[:, 2:4] = np.exp(pred[:, 2:4]) * stride
    person = pred[:, 4] * pred[:, 5]  # objectness × class 0 (person)
    cx, cy, bw, bh = pred[:, 0], pred[:, 1], pred[:, 2], pred[:, 3]
    boxes = np.stack([cx - bw / 2, cy - bh / 2, cx + bw / 2, cy + bh / 2], 1) / ratio
    found = person > score_min
    boxes, person = boxes[found], person[found]
    if not len(boxes):
        return []
    kept = nms(boxes, person, nms_iou)
    return [boxes[i].tolist() for i in kept if person[i] > keep_min]


def box_to_cs(box: Sequence[float], padding: float = 1.25) -> tuple[np.ndarray, np.ndarray]:
    """A box [x0, y0, x1, y1] as its centre and its size × `padding`."""
    x0, y0, x1, y1 = map(float, box)
    return np.array([(x0 + x1) / 2, (y0 + y1) / 2]), np.array([(x1 - x0) * padding, (y1 - y0) * padding])


def fix_aspect(scale: np.ndarray, aspect: float) -> np.ndarray:
    """`scale` (w, h) grown on one side to the width/height ratio `aspect`."""
    w, h = float(scale[0]), float(scale[1])
    return np.array([w, w / aspect]) if w > h * aspect else np.array([h * aspect, h])


def crop_affine(image: Any, center: np.ndarray, scale: np.ndarray, size: tuple[int, int]) -> Any:
    """The region `center` ± `scale` / 2 of `image`, scaled to `size` (w, h) with an affine warp (PIL; outside the
    picture is black)."""
    from PIL import Image

    w, h = size
    sx, sy = float(scale[0]) / w, float(scale[1]) / h
    # PIL maps each output point (x, y) to the input point (a x + b y + c, d x + e y + f).
    data = (sx, 0.0, float(center[0]) - sx * w / 2, 0.0, sy, float(center[1]) - sy * h / 2)
    return image.convert("RGB").transform((w, h), Image.AFFINE, data, resample=Image.BILINEAR, fillcolor=(0, 0, 0))


def simcc_decode(simcc_x: np.ndarray, simcc_y: np.ndarray, split: float = 2.0) -> tuple[np.ndarray, np.ndarray]:
    """Joints (K, 2) in the model input's pixels and their scores (K,) from one person's SimCC outputs (1, K, W·split)
    and (1, K, H·split). A joint's score is the smaller of its two maxima; a joint with no positive maximum scores 0."""
    sx = np.asarray(simcc_x, np.float32).reshape(-1, np.asarray(simcc_x).shape[-1])
    sy = np.asarray(simcc_y, np.float32).reshape(-1, np.asarray(simcc_y).shape[-1])
    locs = np.stack([np.argmax(sx, 1), np.argmax(sy, 1)], -1).astype(np.float32) / split
    vals = np.minimum(sx.max(1), sy.max(1))
    vals = np.where(vals > 0, vals, 0.0)
    return locs, vals


def to_picture(points: np.ndarray, size: tuple[int, int], center: np.ndarray, scale: np.ndarray) -> np.ndarray:
    """Joints in the model input's pixels (`size` = (w, h)) back in the picture's pixels."""
    return points / np.array(size, np.float32) * scale + center - scale / 2


def _input_size(session: Any) -> tuple[int, int]:
    shape = list(session.get_inputs()[0].shape)
    h, w = shape[2], shape[3]
    return (w, h) if isinstance(w, int) and isinstance(h, int) else POSE_SIZE


def dwpose(image: Any, detector: Any, estimator: Any, hands: bool = True, face: bool = True, threshold: float = THRESHOLD) -> dict:
    """The Pose of `image` from DWPose's two ONNX sessions (`yolox_l.onnx`, `dw-ll_ucoco_384.onnx`)."""
    image = image.convert("RGB")
    w, h = image.size
    x, ratio = yolox_input(image)
    boxes = yolox_boxes(detector.run(None, {detector.get_inputs()[0].name: x})[0], ratio)
    size = _input_size(estimator)
    name = estimator.get_inputs()[0].name
    people = []
    for box in boxes:
        center, scale = box_to_cs(box)
        scale = fix_aspect(scale, size[0] / size[1])
        crop = np.asarray(crop_affine(image, center, scale, size), np.float32)
        inp = ((crop - MEAN) / STD).transpose(2, 0, 1)[None].astype(np.float32)
        simcc_x, simcc_y = estimator.run(None, {name: np.ascontiguousarray(inp)})[:2]
        points, scores = simcc_decode(simcc_x, simcc_y)
        points = to_picture(points, size, center, scale) / np.array([w, h], np.float32)
        person = on_picture(from_wholebody(points.tolist(), scores.tolist(), threshold, hands=hands, face=face))
        if person is not None:
            people.append(person)
    return {"width": w, "height": h, "people": people}
