"""Control maps for ControlNets (Open-VFX-Studio-dev plans/2026-12-10-model-engine-stage-2d-control-editor.md, Decisions
1–3): the pictures a guide steers a generation with, made from a reference picture at the reference's size.

Three runners live here (runners/__init__.py registers them):

- `controlmap` (no model): `edges` (canny), `softedge` (XDoG) and `pose` re-rendered from given joints.
- `pose` (`vitpose`): ViTPose (COCO-17) over RT-DETR person boxes; both repositories come in one recipe, the detector's
  from the job's `modelFiles` (see `detector_repo`).
- `pose-dw` (`dwpose`): DWPose's two ONNX files (YOLOX-L boxes, whole-body joints) on onnxruntime, CUDA when it has it.

Inputs: `{kind, image?, settings?, width?, height?, pose?}`; `image` is an absolute path (the reference). Result:
`{"kind": "image", "files": ["control.png"], "pose"?: Pose}` (ovs_engine/pose.py has the Pose shape). The depth runner
makes `depth` and `normal` maps the same way (`normal_from_depth` is here).

Settings: edges `{low, high}` (0–255, default 100/200, cv2.Canny's scale); softedge `{strength}` (0–1, default 0.5);
pose-dw `{hands, face}` (default true). No opencv, no torch.load: numpy, PIL, transformers (safetensors) and ONNX only.

`fit(map, width, height, fill)` puts a map made at the reference's size into the generation's size without distorting
it (letterboxed: black is "nothing here" in pose, edge and soft-edge maps and "far" in depth; a normal map is padded
with the flat normal FLAT_NORMAL instead). addons.py calls it at generate time.
"""

from __future__ import annotations

import math
import types
from pathlib import Path
from typing import Any

import numpy as np

from ovs_engine import pose as poses
from ovs_engine.runners import loading_args, test_image

FILE = "control.png"
EDGES = {"low": 100, "high": 200}
SOFTEDGE = {"strength": 0.5}
DW_DETECTOR = "yolox_l.onnx"
DW_POSE = "dw-ll_ucoco_384.onnx"
FLAT_NORMAL = (128, 128, 255)  # a surface facing the camera
MAX_SIDE = 8192  # a re-rendered pose's width and height


def open_picture(path: str | Path) -> Any:
    """The reference as RGB, turned the way its EXIF says (as the Studio shows it)."""
    from PIL import Image, ImageOps

    with Image.open(path) as img:
        img.load()
        return ImageOps.exif_transpose(img).convert("RGB")


def detector_picture(inputs: dict) -> Any:
    """The reference a detector run reads (`inputs.image`, as the core's control-map jobs send it). A detector recipe run
    as a generator (its form's `source`) is refused by the core; one that still gets here is told what to use."""
    if not inputs.get("image"):
        raise RuntimeError(
            "A pose detector makes control maps, not media: make one with make_control_map (POST /api/controls/make), "
            "then generate with an image model and a ControlNet whose image is the map."
        )
    return open_picture(inputs["image"])


def fit(image: Any, width: int, height: int, fill: tuple[int, int, int] = (0, 0, 0)) -> Any:
    """`image` scaled to fit width × height with its aspect kept, centred on `fill` (letterbox; black by default)."""
    from PIL import Image

    img = image.convert("RGB")
    width, height = int(width), int(height)
    if img.size == (width, height):
        return img
    s = min(width / img.width, height / img.height)
    w, h = max(1, round(img.width * s)), max(1, round(img.height * s))
    canvas = Image.new("RGB", (width, height), tuple(fill))
    canvas.paste(img.resize((w, h), Image.LANCZOS), ((width - w) // 2, (height - h) // 2))
    return canvas


# --- pictures as arrays ----------------------------------------------------------------------------------------------


def _shifts(a: np.ndarray) -> Any:
    """`at(dy, dx)` → a[y + dy, x + dx] with the border repeated, from one padded copy."""
    p = np.pad(a, ((1, 1), (1, 1)), mode="edge")
    h, w = a.shape
    return lambda dy, dx: p[1 + dy : 1 + dy + h, 1 + dx : 1 + dx + w]


def _sobel(a: np.ndarray) -> tuple[np.ndarray, np.ndarray]:
    """3 × 3 Sobel gradients (cv2's kernel and scale), border repeated."""
    at = _shifts(a)
    gx = (at(-1, 1) + 2 * at(0, 1) + at(1, 1)) - (at(-1, -1) + 2 * at(0, -1) + at(1, -1))
    gy = (at(1, -1) + 2 * at(1, 0) + at(1, 1)) - (at(-1, -1) + 2 * at(-1, 0) + at(-1, 1))
    return gx, gy


def _blur(a: np.ndarray, sigma: float) -> np.ndarray:
    """A separable Gaussian blur, border repeated."""
    r = max(1, int(math.ceil(3 * sigma)))
    k = np.exp(-0.5 * (np.arange(-r, r + 1) / sigma) ** 2)
    k /= k.sum()
    p = np.pad(a, ((0, 0), (r, r)), mode="edge")
    a = sum(k[i] * p[:, i : i + a.shape[1]] for i in range(2 * r + 1))
    p = np.pad(a, ((r, r), (0, 0)), mode="edge")
    return sum(k[i] * p[i : i + a.shape[0], :] for i in range(2 * r + 1))


def _rgb(a: np.ndarray) -> Any:
    from PIL import Image

    return Image.fromarray(np.clip(np.floor(a + 0.5), 0, 255).astype(np.uint8), "L").convert("RGB")


# --- edges (canny) ---------------------------------------------------------------------------------------------------


def canny(img: Any, low: float = EDGES["low"], high: float = EDGES["high"]) -> Any:
    """Canny edges, white on black, with cv2.Canny's thresholds (0–255 pictures, 3 × 3 Sobel, L1 magnitude): per pixel
    the colour channel with the strongest gradient, thin edges (non-maximum suppression), then hysteresis (an edge over
    `low` stays when it touches one over `high`, 8-connected)."""
    a = np.asarray(img.convert("RGB"), np.float32)
    grads = [_sobel(a[..., c]) for c in range(3)]
    mags = np.stack([np.abs(gx) + np.abs(gy) for gx, gy in grads])
    best = mags.argmax(0)
    gx = np.choose(best, [g[0] for g in grads])
    gy = np.choose(best, [g[1] for g in grads])
    mag = np.choose(best, mags)

    ax, ay = np.abs(gx), np.abs(gy)
    tan22, tan67 = math.tan(math.radians(22.5)), math.tan(math.radians(67.5))
    horizontal = ay <= ax * tan22  # the gradient points left/right: compare with the left and right neighbours
    vertical = ay > ax * tan67
    same_sign = (gx * gy) > 0
    keep = np.zeros(mag.shape, bool)
    at = _shifts(mag)
    for where, (dy, dx) in (
        (horizontal, (0, 1)),
        (vertical, (1, 0)),
        (~horizontal & ~vertical & same_sign, (1, 1)),
        (~horizontal & ~vertical & ~same_sign, (1, -1)),
    ):
        keep |= where & (mag > at(-dy, -dx)) & (mag >= at(dy, dx))
    thin = np.where(keep, mag, 0)
    return _rgb(hysteresis(thin > low, thin > high) * 255.0)


def hysteresis(weak: np.ndarray, strong: np.ndarray) -> np.ndarray:
    """The `weak` pixels whose 8-connected group of weak pixels holds a `strong` one (`strong` ⊆ `weak`).

    The groups are found once with a union-find over the weak pixels only (hook each edge's roots to the smaller,
    then shortcut every pointer to its root, until no edge joins two roots): the cost follows the number of weak
    pixels, not the length of the longest chain."""
    h, w = weak.shape
    idx = np.flatnonzero(weak)
    n = idx.size
    if n == 0:
        return np.zeros(weak.shape, bool)
    node = np.full(h * w, -1, np.int64)
    node[idx] = np.arange(n)
    ys, xs = np.divmod(idx, w)
    us, vs = [], []
    for dy, dx in ((0, 1), (1, -1), (1, 0), (1, 1)):  # each neighbour pair once
        ok = (ys + dy < h) & (xs + dx >= 0) & (xs + dx < w)
        nb = node[idx[ok] + dy * w + dx]
        linked = nb >= 0
        us.append(np.flatnonzero(ok)[linked])
        vs.append(nb[linked])
    u, v = np.concatenate(us), np.concatenate(vs)
    parent = np.arange(n)
    while True:
        pu, pv = parent[u], parent[v]
        joined = pu != pv
        if not joined.any():
            break
        pu, pv = pu[joined], pv[joined]
        low = np.minimum(pu, pv)
        np.minimum.at(parent, pu, low)  # roots only: every pointer is a root after the shortcut below
        np.minimum.at(parent, pv, low)
        while True:
            up = parent[parent]
            if (up == parent).all():
                break
            parent = up
    held = np.zeros(n, bool)
    held[parent[node[np.flatnonzero(strong & weak)]]] = True
    out = np.zeros(h * w, bool)
    out[idx[held[parent]]] = True
    return out.reshape(weak.shape)


# --- soft edge (XDoG) ------------------------------------------------------------------------------------------------


def softedge(img: Any, strength: float = SOFTEDGE["strength"]) -> Any:
    """Soft edges, light on black: an extended difference of Gaussians (XDoG) per colour channel, the strongest kept (so
    two colours of the same brightness still part). `strength` (0–1) finds more and darker-inked lines (higher tau and
    phi). A flat picture has none."""
    s = min(1.0, max(0.0, float(strength)))
    a = np.asarray(img.convert("RGB"), np.float32) / 255.0
    sigma = max(1.0, min(a.shape[:2]) / 512)
    tau = 0.90 + 0.09 * s
    phi = 20.0 + 180.0 * s
    ink = np.zeros(a.shape[:2], np.float32)
    for c in range(3):
        g = a[..., c]
        d = _blur(g, sigma) - tau * _blur(g, sigma * 1.6)
        ink = np.maximum(ink, np.where(d < 0, -np.tanh(phi * d), 0.0))
    return _rgb(ink * 255.0)


# --- normal from depth -----------------------------------------------------------------------------------------------


def normal_from_depth(depth: Any, background: float = 0.1) -> Any:
    """A normal map from a depth map (near is more): Sobel slopes as x and y, 2π as z, normalised, as RGB 0–255 (a plane
    facing the camera is (128, 128, 255)). `depth` is best the model's float prediction (an 8-bit picture steps, and
    its steps band the normals); a float array or an "F" picture is used as it is, any other picture as grey. Depth is
    spread to 0–255 and the slopes scaled to a 512 px picture, so neither the model's scale nor the size flattens or
    steepens them; the farthest tenth (`background`) is taken as flat, as MiDaS's normal map does."""
    if hasattr(depth, "convert"):
        depth = depth if depth.mode == "F" else depth.convert("L")
    d = np.asarray(depth, np.float32)
    if d.ndim != 2:
        raise RuntimeError(f"a depth map has one channel, not the shape {d.shape}")
    lo, hi = float(d.min()), float(d.max())
    if hi > lo:
        d = (d - lo) * (255.0 / (hi - lo))
    gx, gy = _sobel(d)
    k = min(d.shape) / 512
    gx, gy = gx * k, gy * k
    if hi > lo:
        far = d < background * 255.0
        gx[far] = 0
        gy[far] = 0
    n = np.stack([gx, gy, np.full_like(d, 2 * math.pi)], -1)
    n /= np.sqrt((n**2).sum(-1, keepdims=True))
    from PIL import Image

    return Image.fromarray(np.clip(np.floor(n * 127.5 + 127.5 + 0.5), 0, 255).astype(np.uint8), "RGB")


# --- the `controlmap` runner (no model) ------------------------------------------------------------------------------


def _number(settings: dict, key: str, default: float, lo: float, hi: float) -> float:
    v = settings.get(key, default)
    if v is None:
        v = default
    if isinstance(v, bool) or not isinstance(v, (int, float)) or not math.isfinite(float(v)):
        raise RuntimeError(f"the setting {key} must be a number from {lo:g} to {hi:g}")
    return min(hi, max(lo, float(v)))


def edge_settings(settings: dict) -> tuple[int, int]:
    low = round(_number(settings, "low", EDGES["low"], 0, 255))
    high = round(_number(settings, "high", EDGES["high"], 0, 255))
    return (low, high) if low <= high else (high, low)


def _done(img: Any, out: Path, report: Any, pose: dict | None = None) -> dict:
    img.save(out / FILE)
    report.progress(1.0)
    result: dict = {"kind": "image", "files": [FILE]}
    if pose is not None:
        result["pose"] = pose
    return result


def generate(model: dict, inputs: dict, out: Path, report: Any) -> dict:
    kind = str(inputs.get("kind") or "")
    settings = inputs.get("settings") or {}
    if kind in ("pose", "pose-render"):
        if inputs.get("pose") is None:
            raise RuntimeError("drawing a pose needs its joints (pose)")
        try:
            given = poses.clean(inputs["pose"])
        except ValueError as e:
            raise RuntimeError(f"not a pose: {e}") from None
        w = given["width"] if inputs.get("width") is None else inputs["width"]
        h = given["height"] if inputs.get("height") is None else inputs["height"]
        if not all(isinstance(v, int) and not isinstance(v, bool) and 1 <= v <= MAX_SIDE for v in (w, h)):
            raise RuntimeError(f"a pose picture is 1 to {MAX_SIDE} pixels on each side, not {w} × {h}")
        given = {**given, "width": w, "height": h}
        return _done(poses.render(given, w, h), out, report, given)
    if kind == "edges":
        low, high = edge_settings(settings)
        return _done(canny(open_picture(inputs["image"]), low, high), out, report)
    if kind == "softedge":
        return _done(softedge(open_picture(inputs["image"]), _number(settings, "strength", SOFTEDGE["strength"], 0, 1)), out, report)
    raise RuntimeError(
        f"this runner makes edges, softedge and pose (from joints), not {kind or 'nothing'!r}: depth and normal come "
        "from the depth runner, a pose from a picture from a pose model"
    )


def smoke(model: dict, out: Path, report: Any) -> dict:
    canny(test_image())
    softedge(test_image())
    return {"ok": True}


# --- `pose`: ViTPose with RT-DETR person boxes -----------------------------------------------------------------------


def detector_repo(model: dict) -> tuple[str, str]:
    """The person detector's repository and pinned commit: the one repository of the job's files (`modelFiles`, the
    recipe's `files` as {repo: revision}) that is not the pose model's own."""
    others = [(r, rev) for r, rev in (model.get("files") or {}).items() if r != model.get("repo")]
    if len(others) != 1 or not others[0][1]:
        raise RuntimeError(
            "the pose model's person detector is not in the job (modelFiles needs the detector's repository at its "
            "pinned commit). Install the pose model again."
        )
    return others[0][0], str(others[0][1])


def _device() -> str:
    from ovs_engine.util import device

    try:
        return device()
    except RuntimeError:
        return "cpu"  # small enough to run on the processor


def _load_vitpose(model: dict) -> tuple[Any, Any]:
    """(find_people, keypoints_of) over the loaded RT-DETR and ViTPose (pose.vitpose's callables)."""
    import torch
    from transformers import AutoProcessor, RTDetrForObjectDetection, VitPoseForPoseEstimation

    dev = _device()
    det_repo, det_rev = detector_repo(model)
    det_args = {"revision": det_rev, "trust_remote_code": False}
    det_proc = AutoProcessor.from_pretrained(det_repo, **det_args)
    det = RTDetrForObjectDetection.from_pretrained(det_repo, use_safetensors=True, **det_args).to(dev).eval()
    args = loading_args(model)
    proc = AutoProcessor.from_pretrained(model["repo"], **args)
    net = VitPoseForPoseEstimation.from_pretrained(model["repo"], use_safetensors=True, **args).to(dev).eval()
    person = int((getattr(det.config, "label2id", None) or {}).get("person", 0))

    def find_people(image: Any) -> list:
        inputs = det_proc(images=image, return_tensors="pt").to(dev)
        with torch.no_grad():
            outputs = det(**inputs)
        res = det_proc.post_process_object_detection(outputs, target_sizes=torch.tensor([(image.height, image.width)]), threshold=0.3)[0]
        return [box.tolist() for box, label in zip(res["boxes"], res["labels"]) if int(label) == person]

    def keypoints_of(image: Any, boxes: list) -> list:
        coco = np.array([[x0, y0, x1 - x0, y1 - y0] for x0, y0, x1, y1 in boxes], np.float32)
        inputs = proc(image, boxes=[coco], return_tensors="pt").to(dev)
        with torch.no_grad():
            outputs = net(**inputs)
        found = []
        for r in proc.post_process_pose_estimation(outputs, boxes=[coco])[0]:
            kps, scores = r["keypoints"].tolist(), r["scores"].tolist()
            labels = r["labels"].tolist() if "labels" in r else list(range(len(kps)))
            pts, sc = [[0.0, 0.0]] * 17, [0.0] * 17
            for label, kp, score in zip(labels, kps, scores):
                if 0 <= int(label) < 17:
                    pts[int(label)], sc[int(label)] = kp, score
            found.append((pts, sc))
        return found

    return find_people, keypoints_of


def _vit_generate(model: dict, inputs: dict, out: Path, report: Any) -> dict:
    image = detector_picture(inputs)
    report.message("Loading the pose model…")
    find_people, keypoints_of = _load_vitpose(model)
    report.progress(0.4)
    report.message("Finding people and their joints…")
    p = poses.vitpose(image, find_people, keypoints_of)
    return _done(poses.render(p, *image.size), out, report, p)


def _vit_smoke(model: dict, out: Path, report: Any) -> dict:
    poses.vitpose(test_image(), *_load_vitpose(model))
    return {"ok": True}


# --- `pose-dw`: DWPose on onnxruntime --------------------------------------------------------------------------------


def _load_dwpose(model: dict) -> tuple[Any, Any]:
    """The two DWPose ONNX sessions (detector, pose), on CUDA when onnxruntime has it, else on the processor. The files
    load at the recipe's pinned commit only."""
    if not model.get("revision"):
        raise RuntimeError("DWPose has no pinned version in the job. Install the pose model again.")
    import onnxruntime as ort
    from huggingface_hub import hf_hub_download

    have = ort.get_available_providers()
    providers = [p for p in ("CUDAExecutionProvider", "CPUExecutionProvider") if p in have] or ["CPUExecutionProvider"]

    def session(name: str) -> Any:
        path = hf_hub_download(model["repo"], name, revision=model["revision"])
        return ort.InferenceSession(path, providers=providers)

    return session(DW_DETECTOR), session(DW_POSE)


def _dw_generate(model: dict, inputs: dict, out: Path, report: Any) -> dict:
    image = detector_picture(inputs)
    settings = inputs.get("settings") or {}
    report.message("Loading DWPose…")
    detector, estimator = _load_dwpose(model)
    report.progress(0.4)
    report.message("Finding people and their joints…")
    p = poses.dwpose(image, detector, estimator, hands=settings.get("hands", True) is not False, face=settings.get("face", True) is not False)
    return _done(poses.render(p, *image.size), out, report, p)


def _dw_smoke(model: dict, out: Path, report: Any) -> dict:
    poses.dwpose(test_image(), *_load_dwpose(model))
    return {"ok": True}


vitpose = types.SimpleNamespace(generate=_vit_generate, smoke=_vit_smoke)
dwpose = types.SimpleNamespace(generate=_dw_generate, smoke=_dw_smoke)
