"""Generic runners: one module per kind of model (crates/ovs-core/src/models/runners.rs lists them).

Each module has:
    generate(model: dict, inputs: dict, out: Path, report) -> dict   the result line ({"kind": ...})
    smoke(model: dict, out: Path, report) -> dict                     one tiny run right after installing

`model` is {"repo", "revision", "remoteCode", "files"}: the model always loads at its pinned revision, and runs its own
code only when `remoteCode` is true (the user allowed it for this revision). `files` is the job's `modelFiles`
({repo: revision}, the recipe's files): a recipe bundling a second repository (the pose recipe's person detector) finds
it there at its pin. A runner without a model (`controlmap`) gets `repo` None. `recipe` is the recipe's folder, `adapter`
the name of this PC's build's adapter file: a recipe may bring its model's network in it (`own_network`).

A MODULES value "module:name" is a runner object `name` inside the module (one module holding several runners).
"""

from __future__ import annotations

import importlib
import importlib.metadata
import platform
import re
import sys

MODULES = {
    "diffusers-text-to-image": "diffusers_t2i",
    "sam-mask": "sam_mask",
    "matte": "matte",
    "depth": "depth",
    "detect": "detect",
    "inpaint": "inpaint",
    "asr": "asr",
    "controlmap": "controlmap",
    "pose": "controlmap:vitpose",
    "pose-dw": "controlmap:dwpose",
}


def load(runner_id: str):
    name = MODULES.get(runner_id)
    if not name:
        raise RuntimeError(f"OVS has no runner called {runner_id}")
    module, _, attr = name.partition(":")
    found = importlib.import_module(f"ovs_engine.runners.{module}")
    return getattr(found, attr) if attr else found


def own_network(model: dict):
    """The model as its recipe's own `adapter.py` builds it: `network(folder of its files)` gives a torch module with its
    weights, on the processor. None for a recipe without one."""
    from pathlib import Path

    from ovs_engine.util import python_file, snapshot

    if not model.get("recipe"):
        return None
    file = Path(model["recipe"]) / (model.get("adapter") or "adapter.py")
    if not file.is_file():
        return None
    return python_file(file, model["repo"]).network(snapshot(model["repo"], model.get("revision")))


def loading_args(model: dict) -> dict:
    """from_pretrained arguments every runner passes: the pinned revision, and remote code only when allowed."""
    if model.get("remoteCode") and not model.get("revision"):
        # The model's own code runs only at the commit the user allowed; never at whatever is newest.
        raise RuntimeError("This model runs its own code but has no pinned version. Install it again from the model library.")
    args = {"trust_remote_code": bool(model.get("remoteCode"))}
    if model.get("revision"):
        args["revision"] = model["revision"]
    return args


def test_image(size: int = 256):
    """A small built-in picture for smoke tests: a coloured disc on grey (something to find, mask and measure)."""
    from PIL import Image, ImageDraw

    im = Image.new("RGB", (size, size), (128, 128, 128))
    d = ImageDraw.Draw(im)
    d.ellipse((size // 4, size // 4, size * 3 // 4, size * 3 // 4), fill=(220, 60, 40))
    return im


_VERSIONS: dict | None = None


def engine_versions() -> dict:
    """What this engine process runs on: {python, torch, diffusers, transformers, cuda?}. A package that is not
    installed is left out. Read once per process; every result of a run carries it (the recipe card's `engine`)."""
    global _VERSIONS
    if _VERSIONS is None:
        found: dict = {"python": platform.python_version()}
        for name in ("torch", "diffusers", "transformers"):
            try:
                found[name] = importlib.metadata.version(name)
            except importlib.metadata.PackageNotFoundError:
                continue
        if "torch" in found:
            torch = sys.modules.get("torch")  # never imported just for this
            cuda = getattr(getattr(torch, "version", None), "cuda", None) if torch else None
            if not cuda and torch is None:
                m = re.search(r"\+cu(\d+)$", found["torch"])  # a CUDA wheel: 2.9.0+cu128 -> 12.8
                cuda = f"{m.group(1)[:-1]}.{m.group(1)[-1]}" if m else None
            if cuda:
                found["cuda"] = str(cuda)
        _VERSIONS = found
    return dict(_VERSIONS)
