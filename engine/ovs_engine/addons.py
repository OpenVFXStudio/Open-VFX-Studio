"""LoRAs, ControlNets and IP-Adapters around one run (Open-VFX-Studio-dev plans/2026-12-10-model-engine-stage-2c-add-ons.md,
Decisions 13 and 14).

The core resolves what a run asks for into `inputs["addons"]`, one entry per add-on:

    {"id", "kind": "lora"|"controlnet"|"ipadapter", "dir", "weight"?, "encoder"?, "class"?, "modes"?, "strength",
     "image"?, "mode"?, "start", "end"}

`dir` is the folder holding the add-on's files; `image` an absolute file path (opened with PIL, never `torch.load`);
`mode` a mode name, passed on as its index in `modes` for a union ControlNet.

`applied(pipe, addons, report, controlnets)` is a context manager around the pipeline call. It yields
`(pipe_to_call, extra_kwargs)`:

- LoRAs: `load_lora_weights(dir, weight_name=..., adapter_name=id)` for each, then one `set_adapters` with the strengths.
- IP-Adapter: `load_ip_adapter` (weights and image encoder from the add-on's folder), `set_ip_adapter_scale`, and the
  reference picture as `ip_adapter_image`.
- ControlNet: the module (loaded by the engine, `load_controlnet`, and kept in its memory manager between runs) goes
  into a ControlNet pipeline built with the class constructor over the base pipeline's components and its constructor-only config values (never `from_pipe`, which casts them to float32 in place), the class named by CONTROLNET_PIPELINES;
  the control map goes in as `image` or `control_image` (whichever that pipeline's call takes) with
  `controlnet_conditioning_scale`, `control_guidance_start` and `control_guidance_end` (when its call takes them) and,
  for a union ControlNet, `control_mode`. With the run's `size` (width, height) the map is fitted to it first
  (`fit`: scaled with its aspect kept, letterboxed), since control maps are made at the reference's size and a
  pipeline would otherwise stretch it to the generation's. The bars are black, except for a normal map (the entry's
  `controlKind` is "normal", or without one its `mode` is): there they are the flat normal (128, 128, 255).

On exit, whether the call finished, failed or was cancelled, the LoRAs and the IP-Adapter come off again, so the cached
pipeline is as it was. Any add-on needs torch 2.6 or newer (the spec's floor for loading add-on weights safely); without
add-ons nothing here imports torch.
"""

from __future__ import annotations

import contextlib
import importlib
import inspect
import posixpath
import re
import sys
from pathlib import Path
from typing import Any, Iterator

from ovs_engine.runners.controlmap import FLAT_NORMAL, fit

MIN_TORCH = (2, 6)

# (family pipeline class, ControlNet class) → the ControlNet pipeline class (Decision 14). Anything else is refused.
CONTROLNET_PIPELINES: dict[tuple[str, str], str] = {
    ("StableDiffusionXLPipeline", "ControlNetModel"): "StableDiffusionXLControlNetPipeline",
    ("StableDiffusionXLPipeline", "ControlNetUnionModel"): "StableDiffusionXLControlNetUnionPipeline",
    ("StableDiffusionPipeline", "ControlNetModel"): "StableDiffusionControlNetPipeline",
    ("FluxPipeline", "FluxControlNetModel"): "FluxControlNetPipeline",
    ("QwenImagePipeline", "QwenImageControlNetModel"): "QwenImageControlNetPipeline",
}

GB = 1024**3


def controlnet_pipeline(pipe: Any, cls_name: str) -> str:
    """The ControlNet pipeline class name for `pipe` with the ControlNet class `cls_name`, from CONTROLNET_PIPELINES."""
    base = type(pipe).__name__
    name = CONTROLNET_PIPELINES.get((base, cls_name))
    if name is None:
        raise RuntimeError(f"{base} cannot take a {cls_name} ControlNet (no ControlNet pipeline for that pair)")
    return name


def check_torch() -> Any:
    """The torch module, when it is 2.6 or newer; a plain error before anything loads otherwise."""
    import torch

    found = re.match(r"(\d+)\.(\d+)", str(getattr(torch, "__version__", "")))
    if not found or (int(found[1]), int(found[2])) < MIN_TORCH:
        raise RuntimeError(
            f"Add-ons need torch {MIN_TORCH[0]}.{MIN_TORCH[1]} or newer (this engine has {getattr(torch, '__version__', '?')}). "
            "Update the engine's packages in Settings."
        )
    return torch


def load_controlnet(entry: dict) -> Any:
    """The ControlNet module of `entry`: `<class>.from_pretrained(dir, torch_dtype=bfloat16, use_safetensors=True)` on
    the CPU (the engine's memory manager moves it). A folder holding only the fp16 file (Decision 7) loads with
    `variant="fp16"`."""
    torch = check_torch()
    name = str(entry.get("class") or "")
    diffusers = importlib.import_module("diffusers")
    cls = getattr(diffusers, name, None) if name.isidentifier() else None
    if cls is None:
        raise RuntimeError(f"this diffusers has no {name or 'ControlNet class'} (the add-on may need a newer diffusers)")
    kwargs: dict = {"torch_dtype": torch.bfloat16, "use_safetensors": True}
    folder = Path(str(entry["dir"]))
    if not (folder / "diffusion_pytorch_model.safetensors").is_file() and (
        folder / "diffusion_pytorch_model.fp16.safetensors"
    ).is_file():
        kwargs["variant"] = "fp16"
    return cls.from_pretrained(str(folder), **kwargs)


def size_gb(directory: str | Path) -> float:
    """The size of an add-on's weights for the memory manager: its .safetensors files, in GB."""
    root = Path(directory)
    return sum(f.stat().st_size for f in root.rglob("*.safetensors") if f.is_file()) / GB


def _open_image(path: str) -> Any:
    from PIL import Image

    with Image.open(path) as img:
        img.load()
        return img.convert("RGB")


def _label(entry: dict) -> str:
    return str(entry.get("name") or entry.get("id"))


@contextlib.contextmanager
def applied(
    pipe: Any,
    addons: list[dict],
    report: Any,
    controlnets: dict[str, Any] | None = None,
    size: tuple[int, int] | None = None,
) -> Iterator[tuple[Any, dict]]:
    if not addons:
        yield pipe, {}
        return
    check_torch()
    modules = controlnets if controlnets is not None else getattr(report, "controlnets", None) or {}
    loras = [a for a in addons if a.get("kind") == "lora"]
    ips = [a for a in addons if a.get("kind") == "ipadapter"]
    cns = [a for a in addons if a.get("kind") == "controlnet"]
    other = [a for a in addons if a.get("kind") not in ("lora", "ipadapter", "controlnet")]
    if other:
        raise RuntimeError(f"unknown add-on kind {other[0].get('kind')!r}")
    if len(cns) > 1 or len(ips) > 1:
        raise RuntimeError("one ControlNet and one IP-Adapter at most per run")

    if ips and type(pipe).__name__ == "FluxPipeline":
        raise RuntimeError("FLUX takes LoRAs and a ControlNet only for now, not an IP-Adapter")

    # Everything that can be refused is refused before anything loads.
    plan = _plan_controlnet(pipe, cns[0], modules) if cns else None
    for entry in ips:
        _need_image(entry, "reference picture")

    names: list[str] = []
    ip_loaded = False
    try:
        for entry in loras:
            report.check()
            adapter = _adapter_name(entry)
            try:
                pipe.load_lora_weights(str(entry["dir"]), weight_name=entry.get("weight"), adapter_name=adapter, use_safetensors=True)
            except Exception as e:  # noqa: BLE001 - diffusers raises many kinds for a LoRA of another model
                _quietly(pipe.delete_adapters, [adapter])  # a half-loaded adapter must not stay
                raise RuntimeError(f"{_label(entry)} does not fit this model: {e}") from e
            names.append(adapter)
        if names:
            pipe.set_adapters(names, adapter_weights=[float(a.get("strength", 1.0)) for a in loras])
        extra: dict = {}
        for entry in ips:
            report.check()
            ip_loaded = True  # before the load: diffusers registers the image encoder before a later step can fail
            _load_ip_adapter(pipe, entry)
            extra["ip_adapter_image"] = _open_image(entry["image"])
        call = pipe
        if plan is not None:
            report.check()
            call, more = _controlnet_call(pipe, plan, size)
            extra.update(more)
        yield call, extra
    finally:
        if ip_loaded:
            _quietly(pipe.unload_ip_adapter)
            _drop_image_encoder(pipe)
        if names:
            _remove_loras(pipe, names)


def _adapter_name(entry: dict) -> str:
    return str(entry["id"]).replace(".", "_")  # peft keeps adapter names as module-dict keys: no dots


def _quietly(fn: Any, *args: Any) -> bool:
    """A clean-up step: an error in it must not hide the run's own error."""
    try:
        fn(*args)
        return True
    except Exception as e:  # noqa: BLE001
        print(f"add-on clean-up: {type(e).__name__}: {e}", file=sys.stderr, flush=True)
        return False


def _drop_image_encoder(pipe: Any) -> None:
    """`load_ip_adapter` puts the CLIP image encoder on the pipe's device, outside the memory manager. diffusers 0.43's
    `unload_ip_adapter` sets `pipe.image_encoder` to None; where it does not, it is dropped here so the GPU gets it back."""
    if getattr(pipe, "image_encoder", None) is not None:
        try:
            pipe.image_encoder = None
        except Exception as e:  # noqa: BLE001
            print(f"add-on clean-up: {type(e).__name__}: {e}", file=sys.stderr, flush=True)


def _remove_loras(pipe: Any, names: list[str]) -> None:
    if not _quietly(pipe.delete_adapters, names):
        _quietly(pipe.unload_lora_weights)


def _need_image(entry: dict, what: str) -> None:
    if not entry.get("image"):
        raise RuntimeError(f"{_label(entry)} needs a {what} image")


def _load_ip_adapter(pipe: Any, entry: dict) -> None:
    weight = str(entry.get("weight") or "").replace("\\", "/")
    if not weight:
        raise RuntimeError(f"{_label(entry)} names no IP-Adapter weight file")
    subfolder, name = posixpath.split(weight)
    encoder = str(entry.get("encoder") or "").replace("\\", "/")
    # diffusers joins an encoder name without "/" to `subfolder`; one with "/" is taken from the folder's root as is.
    folder = (encoder if "/" in encoder else f"./{encoder}") if encoder else None
    pipe.load_ip_adapter(str(entry["dir"]), subfolder=subfolder, weight_name=name, image_encoder_folder=folder)
    pipe.set_ip_adapter_scale(float(entry.get("strength", 0.6)))


def _plan_controlnet(pipe: Any, entry: dict, modules: dict) -> dict:
    _need_image(entry, "control map")
    module = modules.get(entry["id"])
    if module is None:
        raise RuntimeError(f"the ControlNet {_label(entry)} is not loaded")
    cls_name = type(module).__name__
    plan = {"entry": entry, "module": module, "cls": cls_name, "pipeline": controlnet_pipeline(pipe, cls_name)}
    modes = entry.get("modes") or []
    if modes and cls_name.endswith("UnionModel") and entry.get("mode") not in modes:
        raise RuntimeError(f"{_label(entry)} needs a mode, one of: {', '.join(map(str, modes))}")
    return plan


def _bars(entry: dict) -> tuple[int, int, int]:
    """The letterbox colour for `entry`'s control map: the flat normal for a normal map, black for every other kind.
    The guide's kind is `controlKind` (the core names it), else read from a union ControlNet's `mode`."""
    kind = entry.get("controlKind")
    if kind is None:
        kind = "normal" if str(entry.get("mode") or "").strip().lower() == "normal" else None
    return FLAT_NORMAL if kind == "normal" else (0, 0, 0)


def _controlnet_call(pipe: Any, plan: dict, size: tuple[int, int] | None = None) -> tuple[Any, dict]:
    entry, module, cls_name = plan["entry"], plan["module"], plan["cls"]
    cls = getattr(importlib.import_module("diffusers"), plan["pipeline"], None)
    if cls is None:
        raise RuntimeError(f"this diffusers has no {plan['pipeline']} (the model may need a newer diffusers)")
    # Not `from_pipe`: it casts every shared component (and the kept ControlNet) to float32 in place. The constructor
    # over the base pipeline's own components moves and casts nothing.
    keys = [k for k in inspect.signature(cls.__init__).parameters if k not in ("self", "controlnet")]
    components = getattr(pipe, "components", {})
    # Constructor-only config values (force_zeros_for_empty_prompt, add_watermarker, ...) are not components: carried
    # over from the base pipeline's config, else the ControlNet pipeline would use its class defaults.
    config = getattr(pipe, "config", None)
    options = {k: getattr(config, k) for k in keys if k not in components and config is not None and hasattr(config, k)}
    call = cls(**{k: v for k, v in components.items() if k in keys}, **options, controlnet=module)
    params = inspect.signature(call.__call__).parameters
    takes_any = any(p.kind is inspect.Parameter.VAR_KEYWORD for p in params.values())

    def takes(name: str) -> bool:
        return takes_any or name in params

    union = cls_name.endswith("UnionModel")
    image = _open_image(entry["image"])
    if size is not None:
        image = fit(image, *size, fill=_bars(entry))  # made at the reference's size: letterboxed, never stretched
    extra: dict = {
        ("control_image" if "control_image" in params else "image"): [image] if union else image,
        "controlnet_conditioning_scale": float(entry.get("strength", 0.8)),
    }
    for key, field, default in (("control_guidance_start", "start", 0.0), ("control_guidance_end", "end", 1.0)):
        if takes(key):
            extra[key] = float(entry.get(field, default))
    modes = entry.get("modes") or []
    if modes and (union or "control_mode" in params):
        mode = entry.get("mode")
        if mode not in modes:
            raise RuntimeError(f"{_label(entry)} needs a mode, one of: {', '.join(map(str, modes))}")
        index = list(modes).index(mode)
        extra["control_mode"] = [index] if union else index
    return call, extra
