"""Model families (Open-VFX-Studio-dev specs/2026-12-09-model-engine-design.md): `families/<id>/family.json` + `family.py`.

`family.py` contract:
    CLASSES: dict[str, str]                      each part's class, "library:Class"
    load_part(part, variant, path) -> object     optional: loads one part itself (else the engine's torch loading)
    build(parts: dict, files: dict) -> object    the pipeline from the loaded parts; `files` is the run's files
                                                 (`files["shared"]`: the folder of the recipe's shared files)
    run(pipe, inputs: dict, out: Path, report) -> dict
    decode(pipe, latents, report) -> object      optional: latents to pictures, for a pipeline's `kit.decode` (kit.py)

`report` (engine.Report) offers progress(0..1), message(text), check() (raises Cancelled once the run is cancelled),
cancelled, place(part) -> "gpu" | "ramThenGpu" | "offload" (the run's pick), and for each part of the run:
    use(part) -> object      the part on the GPU, whole. A "ramThenGpu" part waits in RAM until `run` uses it; a "gpu"
                             part is on the GPU when `run` starts, but using another part may have parked it, so `run`
                             uses each part right before it computes. Other parts of the run may be parked to RAM to
                             make room, never dropped.
    park(part)               the part back to RAM ("ramThenGpu" parts after their use).
    offload(part) -> object  block offloading for a part placed "offload": it stays in RAM and streams its blocks to the
                             GPU while it computes (slow). Never `use` such a part.
    drop(part)               frees the part from the GPU and RAM for the rest of the run (a part used once per run,
                             e.g. a big text encoder after the prompt); the next run loads it again.
    on_gpu(part) -> bool     whether the part is on the GPU now (a "gpu" part may wait in RAM for its turn).
Moving a part in place (torch's Module.to, offloading hooks) keeps the pipeline's reference valid; use the returned
object if in doubt.

Torch loading (no `load_part` in family.py): a diffusers-format part is `Class.from_pretrained(path, torch_dtype=...)`
from the part's folder; a `gguf` variant is `Class.from_single_file(path, quantization_config=GGUFQuantizationConfig(
compute_dtype=bfloat16), torch_dtype=bfloat16)`, its config read from `<shared>/<part>/config.json` when the recipe's
shared files hold one (else diffusers looks for it, which fails offline); an `fp8` variant loads in bfloat16 and is
stored in float8_e4m3fn with layerwise casting. The dtype comes from `dtype_for`.
"""

from __future__ import annotations

import hashlib
import importlib
import importlib.util
import json
import re
import sys
from dataclasses import dataclass
from pathlib import Path
from types import ModuleType

from ovs_engine.util import device_of


class Cancelled(Exception):
    """Raised by a run's report (progress, message, check) once the run is cancelled."""


@dataclass
class FamilySpec:
    data: dict  # family.json
    module: ModuleType  # family.py
    dir: Path
    model: str = ""  # the model's id in OVS: two makers may call their families alike
    code: str = ""  # `code_of` the folder as it was read

    @property
    def id(self) -> str:
        return self.model or str(self.data["id"])

    def variant(self, part: str, variant_id: str) -> dict:
        """The variant `variant_id` of `part` from family.json."""
        p = (self.data.get("parts") or {}).get(part)
        if p is None:
            raise RuntimeError(f"the {self.id} family has no part {part!r}")
        for v in p.get("variants") or []:
            if v.get("id") == variant_id:
                return v
        raise RuntimeError(f"the {self.id} family's {part} has no variant {variant_id!r}")


def code_of(dir: str | Path) -> str:
    """What is in the folder's `family.json` and `family.py`: another text after an update."""
    of = hashlib.sha256()
    for name in ("family.json", "family.py"):
        file = Path(dir) / name
        of.update(hashlib.sha256(file.read_bytes() if file.is_file() else b"").digest())
    return of.hexdigest()


def load_family(dir: str | Path, model: str = "") -> FamilySpec:
    """Reads `family.json` and imports `family.py` from the folder (any path: spaces, Korean), as the family of `model`."""
    d = Path(dir)
    stamp = code_of(d)
    data = json.loads((d / "family.json").read_text(encoding="utf-8"))
    code = d / "family.py"
    if not code.is_file():
        raise RuntimeError(f"missing family.py in {d}")
    name = "ovs_family_" + re.sub(r"\W", "_", model or str(data.get("id", d.name)))
    spec = importlib.util.spec_from_file_location(name, code)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"cannot import {code}")
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module  # dataclasses and pickling inside family.py look themselves up here
    try:
        spec.loader.exec_module(module)
    except BaseException:
        sys.modules.pop(name, None)
        raise
    return FamilySpec(data=data, module=module, dir=d, model=model, code=stamp)


# A part's own `precision` (the core's family check allows the same three: family.rs `PART_PRECISIONS`).
_PRECISION = {
    "fp32": "float32",
    "bf16": "bfloat16",
    "fp16": "float16",
}


def _quantised(variant: dict) -> bool:
    return variant.get("format") == "gguf" or variant.get("precision") == "fp8" or variant.get("format") == "fp8"


def dtype_for(part: dict, variant: dict) -> str:
    """The torch dtype name a part computes in. GGUF and FP8 variants compute in bfloat16; else the part's own
    `precision` when family.json sets one; a decoder without one runs in float32 (a bf16 VAE bands and blurs); else
    bfloat16 (float16 for an fp16 variant). An unknown part precision is a ValueError (never a silent bfloat16)."""
    own = part.get("precision")
    if own and str(own) not in _PRECISION:
        raise ValueError(f"part precision {own!r} is not one of {', '.join(_PRECISION)}")
    if _quantised(variant):
        return "bfloat16"
    if own:
        return _PRECISION[str(own)]
    if part.get("role") == "decoder":
        return "float32"
    return "float16" if variant.get("precision") == "fp16" else "bfloat16"


def size_gb(part: dict, variant: dict) -> float:
    """What a loaded part holds, for the memory manager. A variant's `vramGb` is its stored precision; a bf16/fp16
    variant loaded in float32 (a decoder) is twice that."""
    gb = float(variant.get("vramGb") or 0)
    if dtype_for(part, variant) == "float32" and variant.get("precision") in ("bf16", "fp16"):
        gb *= 2
    return gb


def load_part(
    spec: FamilySpec, part: str, variant: dict, path: str | None, mover, shared: str | None = None
) -> object:
    """Loads one part (on the CPU: the memory manager moves it). The family's own `load_part` when it has one.
    `shared`: the folder of the recipe's shared files (a GGUF part's config comes from there).
    A GGUF part is read memory-mapped (`gguf_map`), whether diffusers or the family's own code calls diffusers' loader."""
    if variant.get("format") == "gguf" or str(variant.get("file") or "").endswith(".gguf"):
        from ovs_engine import gguf_map

        gguf_map.install()
    own = getattr(spec.module, "load_part", None)
    if callable(own):
        return own(part, variant, path)
    return _load_with_torch(spec, part, variant, path, shared)


def offload(module: object) -> object:
    """Block offloading for a part too big for the GPU budget: it stays in RAM and its blocks go to the GPU one at a
    time while it computes. A diffusers model uses diffusers' group offloading (block level, one block per group); any
    other module (a transformers model) accelerate's cpu_offload (its weights move in layer by layer). Slow."""
    import torch  # inside: the engine and its tests start without torch

    gpu = torch.device(device_of(torch))
    if callable(getattr(module, "enable_group_offload", None)):
        module.enable_group_offload(
            onload_device=gpu,
            offload_device=torch.device("cpu"),
            offload_type="block_level",
            num_blocks_per_group=1,
        )
        return module
    from accelerate import cpu_offload

    cpu_offload(module, execution_device=gpu)
    return module


def _class_ref(spec: FamilySpec, part: str) -> tuple[str, str]:
    ref = (getattr(spec.module, "CLASSES", None) or {}).get(part)
    if not ref or ":" not in ref:
        raise RuntimeError(f"the {spec.id} family has no class for part {part!r} (CLASSES wants 'library:Class')")
    library, name = ref.split(":", 1)
    if library not in ("diffusers", "transformers"):
        raise RuntimeError(f"the {spec.id} family's {part} class {ref!r} is not a diffusers or transformers class")
    return library, name


def _on_file_pages(t: object) -> bool:
    """Whether a CPU tensor's memory is a file's pages (memory-mapped, as `torch.from_numpy` of a GGUF reader's arrays
    gives: storage torch did not allocate, which it cannot resize) rather than RAM torch allocated."""
    try:
        return not t.untyped_storage().resizable()  # type: ignore[attr-defined]
    except Exception:  # noqa: BLE001
        return False


def mark_file_backed(module: object) -> bool:
    """Remembers, for each of `module`'s weights that lives on its file's pages (a GGUF read memory-mapped), where
    that is, so that parking it later points the weight back there instead of copying it from the GPU into fresh RAM
    ([`restore_file_backed`]). Weights are followed by identity (a LoRA wrapper renaming a layer does not lose them);
    what is not on file pages is counted in `_ovs_private_gb`. False when nothing is. Spec
    2026-12-19-model-speed-design.md in ovs-dev."""
    state = getattr(module, "state_dict", None)
    if not callable(state):
        return False
    masters: list = []
    private = 0
    seen: set = set()
    for t in state(keep_vars=True).values():
        if t is None or id(t) in seen or getattr(getattr(t, "device", None), "type", None) != "cpu":
            continue
        seen.add(id(t))
        if _on_file_pages(t):
            masters.append((t, t.data))
        else:
            private += t.numel() * t.element_size()
    module._ovs_masters = masters  # type: ignore[attr-defined]
    module._ovs_private_gb = private / 1024**3  # type: ignore[attr-defined]
    return bool(masters)


def file_backed(obj: object, variant: dict) -> bool:
    """Whether a part just loaded for `variant` keeps its weights on its file's pages (a GGUF, read memory-mapped by
    `gguf_map` or the family's own reader); marks it so ([`mark_file_backed`])."""
    gguf = variant.get("format") == "gguf" or str(variant.get("file") or "").endswith(".gguf")
    return gguf and mark_file_backed(obj)


def restore_file_backed(module: object) -> None:
    """Points a marked module's weights back at their file's pages ([`mark_file_backed`]). A weight changed since it
    was loaded (another shape or type) is left alone."""
    masters = getattr(module, "_ovs_masters", None)
    if not masters:
        return
    import torch

    for t, master in masters:
        if t.device.type == "cpu" and t.data_ptr() == master.data_ptr():
            continue
        if t.shape != master.shape or t.dtype != master.dtype:
            continue
        if torch._has_compatible_shallow_copy_type(t, master):
            t.data = master  # the same object: its own attributes (a GGUF quant type) stay


def _load_with_torch(spec: FamilySpec, part: str, variant: dict, path: str | None, shared: str | None = None) -> object:
    if not path:
        raise RuntimeError(f"no files for the {spec.id} family's {part}")
    library, name = _class_ref(spec, part)
    if variant.get("format") == "gguf" and library != "diffusers":
        raise RuntimeError(f"GGUF variants are supported for diffusers parts only; {part} is a {library} {name}")
    import torch  # inside: the engine and its tests start without torch

    cls = getattr(importlib.import_module(library), name)

    info = (spec.data.get("parts") or {}).get(part) or {}
    dtype = getattr(torch, dtype_for(info, variant))
    if variant.get("format") == "gguf":
        from diffusers import GGUFQuantizationConfig

        local = {}
        if shared and (Path(shared) / part / "config.json").is_file():
            local = {"config": str(shared), "subfolder": part}  # read here, not looked up on the Hub
        return cls.from_single_file(
            str(path),
            quantization_config=GGUFQuantizationConfig(compute_dtype=torch.bfloat16),
            torch_dtype=torch.bfloat16,
            **local,
        )
    model = cls.from_pretrained(str(path), torch_dtype=dtype)
    if _quantised(variant):  # fp8: stored in float8, computed in bfloat16
        if hasattr(model, "enable_layerwise_casting"):
            model.enable_layerwise_casting(storage_dtype=torch.float8_e4m3fn, compute_dtype=torch.bfloat16)
        else:  # a transformers model
            from diffusers.hooks import apply_layerwise_casting

            apply_layerwise_casting(model, storage_dtype=torch.float8_e4m3fn, compute_dtype=torch.bfloat16)
    return model
