"""Linear layers whose weights stay in a format the GPU multiplies in, so a quantized model is not unpacked to bfloat16
on every step (spec 2026-12-19-model-speed-design.md in ovs-dev).

`Fp8Linear` keeps float8 e4m3 weights with a scale per output row. On a card that multiplies fp8 (RTX 40 and 50) it
scales each input row to fp8 too and calls `torch._scaled_mm`; elsewhere (a CPU, an RTX 30, a shape the kernel cannot
take) it unpacks the weight to bfloat16 and multiplies as before, so the same file runs everywhere.

`quantize(model, "fp8")` turns a loaded model's Linear layers into these (the first and last projections and norms
stay); `load_fp8(file)` reads an fp8 checkpoint memory-mapped (ComfyUI's documented `fp8_scaled` layout, a
`<layer>.weight_scale` beside each float8 weight, or our own `<layer>.scale`); `merge_lora` folds a LoRA into a layer
once instead of adding it on every step.
"""

from __future__ import annotations

from typing import Any

import torch
import torch.nn.functional as F
from torch import nn

FP8 = torch.float8_e4m3fn
FP8_MAX = 448.0
# Layers kept as they are: the model's own first and last projections (by their full name: a block's `proj_out` is
# quantized) and any layer whose own name says norm or embedding (small, and the most sensitive to rounding).
SKIP_TOP = ("proj_in", "proj_out")
SKIP_LEAF = ("norm", "embed")


def native(fmt: str) -> bool:
    """Whether this PC's GPU multiplies in `fmt`: "fp8" from compute capability 8.9 (RTX 40), "int8" from 8.0 (RTX 30)."""
    if not torch.cuda.is_available():
        return False
    need = {"fp8": (8, 9), "int8": (8, 0)}.get(fmt)
    if need is None:
        return False
    return torch.cuda.get_device_capability() >= need


def shape_ok(in_features: int, out_features: int) -> bool:
    """Whether the fp8/int8 kernels take a layer of this shape (both sizes multiples of 16)."""
    return in_features % 16 == 0 and out_features % 16 == 0


def _row_scale(w: torch.Tensor) -> torch.Tensor:
    return (w.abs().amax(dim=1).float() / FP8_MAX).clamp(min=1e-12)


class Fp8Linear(nn.Module):
    """A Linear with float8 weights (`[out, in]`) and a float32 scale per output row (or one for all)."""

    def __init__(self, weight: torch.Tensor, scale: torch.Tensor, bias: torch.Tensor | None = None,
                 compute_dtype: torch.dtype = torch.bfloat16, full_precision: bool = False) -> None:
        super().__init__()
        if weight.dtype != FP8:
            raise ValueError(f"an Fp8Linear's weight is float8_e4m3fn, not {weight.dtype}")
        out_features, in_features = weight.shape
        scale = scale.float().reshape(-1)
        # one scale for the whole weight (ComfyUI's fp8_scaled files): the kernel takes it as is, nothing after it
        self.uniform = scale.numel() == 1
        if scale.numel() == 1:
            scale = scale.expand(out_features).contiguous()
        self.in_features, self.out_features = in_features, out_features
        self.compute_dtype = compute_dtype
        # kept in fp8, multiplied in compute_dtype (a checkpoint's note for a layer whose inputs fp8 rounds badly)
        self.full_precision = full_precision
        self.register_buffer("weight", weight)
        self.register_buffer("scale", scale)
        self.register_buffer("bias", None if bias is None else bias.to(compute_dtype))
        self.last_fast = False  # whether the last forward multiplied in fp8 (for tests and timing)

    @classmethod
    def from_linear(cls, linear: nn.Linear, compute_dtype: torch.dtype = torch.bfloat16) -> "Fp8Linear":
        w = linear.weight.detach().float()
        scale = _row_scale(w)
        weight = (w / scale[:, None]).clamp(-FP8_MAX, FP8_MAX).to(FP8)
        bias = None if linear.bias is None else linear.bias.detach()
        return cls(weight, scale, bias, compute_dtype)

    def unpacked(self) -> torch.Tensor:
        """The weight as `compute_dtype`."""
        return (self.weight.float() * self.scale[:, None]).to(self.compute_dtype)

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        lead = x.shape[:-1]
        x2 = x.reshape(-1, self.in_features)
        if self.fast_for(x2):
            out = _fp8_mm(x2, self.weight, self.scale, self.compute_dtype, uniform=self.uniform)
            if self.bias is not None:
                out = out + self.bias
            self.last_fast = True
        else:
            bias = None if self.bias is None else self.bias.to(self.compute_dtype)
            out = F.linear(x2.to(self.compute_dtype), self.unpacked().to(x2.device), bias)
            self.last_fast = False
        return out.reshape(*lead, self.out_features)

    def fast_for(self, x2: Any) -> bool:
        """Whether the 2-D input `x2` is multiplied in fp8 here."""
        return (not self.full_precision and x2.is_cuda and x2.shape[0] > 0
                and shape_ok(self.in_features, self.out_features) and native("fp8"))

    def extra_repr(self) -> str:
        return f"in_features={self.in_features}, out_features={self.out_features}, fp8"


# Whether torch's fp8 kernel on this GPU takes a scale per row of each input ("rowwise"); None until tried.
_ROWWISE: bool | None = None


def _fp8_mm(x: torch.Tensor, weight: torch.Tensor, w_scale: torch.Tensor, out_dtype: torch.dtype,
            uniform: bool = False) -> torch.Tensor:
    """`x @ (weight * w_scale).T` with both sides in fp8. Where the kernel takes a scale per row (Hopper, Ada), each
    input row is scaled to fp8's range; where it takes one per side (RTX 50 under torch 2.11), the input gets one scale
    and the weight its own (`uniform`) or, scaled per row, multiplies the output once."""
    global _ROWWISE
    b = weight.t()  # column-major, as the kernel wants
    if _ROWWISE is not False:
        a_scale = (x.abs().amax(dim=1, keepdim=True).float() / FP8_MAX).clamp(min=1e-12)
        a8 = (x.float() / a_scale).clamp(-FP8_MAX, FP8_MAX).to(FP8)
        try:
            out = torch._scaled_mm(a8, b, scale_a=a_scale, scale_b=w_scale.view(1, -1), out_dtype=out_dtype)
            _ROWWISE = True
            return out
        except torch.OutOfMemoryError:
            raise  # the kernel works; the GPU is short now: the family's own retry decides
        except RuntimeError:
            _ROWWISE = False  # this GPU's kernel takes no rowwise scales
    # One scale per side: 21.9 ms against bf16's 43.0 on an RTX 5090 at H3's size; a float32 output scaled afterwards
    # by row and column took 37.3 ms (2026-12-19).
    a_one = (x.abs().amax().float() / FP8_MAX).clamp(min=1e-12)
    a8 = (x / a_one.to(x.dtype)).clamp(-FP8_MAX, FP8_MAX).to(FP8)
    if uniform:
        return torch._scaled_mm(a8, b, scale_a=a_one, scale_b=w_scale[:1].reshape(()), out_dtype=out_dtype)
    one = torch.ones((), device=x.device, dtype=torch.float32)
    out = torch._scaled_mm(a8, b, scale_a=a_one, scale_b=one, out_dtype=out_dtype)
    return out.mul_(w_scale.view(1, -1).to(out_dtype))


INT8_MAX = 127.0
GROUP = 256  # inputs rotated together


def hadamard(n: int) -> torch.Tensor:
    """The orthonormal Hadamard matrix of size `n` (a power of two), Sylvester's construction."""
    h = torch.ones(1, 1)
    while h.shape[0] < n:
        h = torch.cat([torch.cat([h, h], 1), torch.cat([h, -h], 1)], 0)
    return h / (n**0.5)


def _rotate(x: torch.Tensor, h: torch.Tensor) -> torch.Tensor:
    """`x` (`[..., K]`) with each group of `h`'s size along K multiplied by `h`."""
    g = h.shape[0]
    shape = x.shape
    return (x.reshape(*shape[:-1], shape[-1] // g, g) @ h.to(x.device, x.dtype)).reshape(shape)


class Int8Linear(nn.Module):
    """A Linear with int8 weights and a scale per output row, its inputs rotated in groups of [`GROUP`] (the weights
    were rotated the same way, so the product is unchanged) and quantized per row on the fly. Multiplies in int8 with
    `torch._int_mm` on a GPU that can (RTX 30 and newer); elsewhere unpacks to bfloat16."""

    def __init__(self, weight: torch.Tensor, scale: torch.Tensor, bias: torch.Tensor | None, group: int | None,
                 compute_dtype: torch.dtype = torch.bfloat16) -> None:
        super().__init__()
        self.out_features, self.in_features = weight.shape
        self.group = group
        self.compute_dtype = compute_dtype
        self.register_buffer("weight", weight)
        self.register_buffer("scale", scale.float().reshape(-1))
        self.register_buffer("bias", None if bias is None else bias.to(compute_dtype))
        self.register_buffer("h", hadamard(group) if group else None)
        self.last_fast = False

    @classmethod
    def from_weight(cls, w: torch.Tensor, bias: torch.Tensor | None,
                    compute_dtype: torch.dtype = torch.bfloat16) -> "Int8Linear":
        """From a full-precision weight `[out, in]` (a bf16 Linear's, or an fp8 one unpacked)."""
        w = w.detach().float()
        group = GROUP if w.shape[1] % GROUP == 0 else None
        if group:
            w = _rotate(w, hadamard(group))
        scale = (w.abs().amax(dim=1) / INT8_MAX).clamp(min=1e-12)
        weight = torch.round(w / scale[:, None]).clamp(-INT8_MAX, INT8_MAX).to(torch.int8)
        return cls(weight, scale, None if bias is None else bias.detach(), group, compute_dtype)

    @classmethod
    def from_linear(cls, linear: nn.Linear, compute_dtype: torch.dtype = torch.bfloat16) -> "Int8Linear":
        return cls.from_weight(linear.weight, linear.bias, compute_dtype)

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        lead = x.shape[:-1]
        x2 = x.reshape(-1, self.in_features).to(self.compute_dtype)
        if self.h is not None:
            x2 = _rotate(x2, self.h)
        if self._int8_ok(x2):
            a_scale = (x2.abs().amax(dim=1, keepdim=True).float() / INT8_MAX).clamp(min=1e-12)
            a8 = torch.round(x2.float() / a_scale).clamp(-INT8_MAX, INT8_MAX).to(torch.int8)
            out = _int_mm(a8, self.weight.t())
            out = (out.float() * a_scale * self.scale.view(1, -1)).to(self.compute_dtype)
            self.last_fast = True
        else:
            w = (self.weight.float() * self.scale[:, None]).to(self.compute_dtype).to(x2.device)
            out = F.linear(x2, w)
            self.last_fast = False
        if self.bias is not None:
            out = out + self.bias.to(out.device)
        return out.reshape(*lead, self.out_features)

    def _int8_ok(self, x2: torch.Tensor) -> bool:
        """Whether this call multiplies in int8: a GPU that can, and what torch._int_mm takes (more than 16 rows, both
        widths multiples of 8; [`shape_ok`] asks 16)."""
        return x2.is_cuda and x2.shape[0] > 16 and shape_ok(self.in_features, self.out_features) and native("int8")

    def extra_repr(self) -> str:
        return f"in_features={self.in_features}, out_features={self.out_features}, int8, group={self.group}"


def _int_mm(a: torch.Tensor, b: torch.Tensor) -> torch.Tensor:
    """int8 × int8 → int32: torch._int_mm on the GPU, an exact float64 product elsewhere (tests on a CPU)."""
    if a.is_cuda:
        return torch._int_mm(a, b)
    return (a.double() @ b.double()).to(torch.int32)


def layer(weight_fp8: torch.Tensor, scale: torch.Tensor, bias: torch.Tensor | None) -> nn.Module:
    """The fast layer for an fp8 checkpoint's Linear on this PC: fp8 where the GPU multiplies fp8, int8 (made from the
    same weights) where it multiplies only int8, else fp8 unpacked per call."""
    if not native("fp8") and native("int8"):
        s = scale.float().reshape(-1)
        w = weight_fp8.float() * (s[:, None] if s.numel() > 1 else s)
        return Int8Linear.from_weight(w, bias)
    return Fp8Linear(weight_fp8, scale, bias)


def quantize(module: nn.Module, fmt: str, skip_top: tuple[str, ...] = SKIP_TOP,
             skip_leaf: tuple[str, ...] = SKIP_LEAF) -> int:
    """Replaces `module`'s Linear layers with `fmt` layers ("fp8", "int8", or "auto": fp8 where the GPU multiplies
    fp8, else int8 where it multiplies int8, else none), but those whose full name is one of `skip_top` or whose own
    name holds one of `skip_leaf`; the count."""
    if fmt == "auto":
        fmt = "fp8" if native("fp8") else "int8" if native("int8") else ""
        if not fmt:
            return 0
    make = {"fp8": Fp8Linear.from_linear, "int8": Int8Linear.from_linear}.get(fmt)
    if make is None:
        raise ValueError(f"no fast layer for {fmt!r}")
    done = 0
    for name, parent in list(module.named_modules()):
        for child_name, child in list(parent.named_children()):
            full = f"{name}.{child_name}" if name else child_name
            skipped = full in skip_top or any(s in child_name for s in skip_leaf)
            if isinstance(child, nn.Linear) and not skipped:
                setattr(parent, child_name, make(child))
                done += 1
    return done


def merge_lora(layer: nn.Module, down: torch.Tensor, up: torch.Tensor, scale: float) -> None:
    """Folds a LoRA (`up @ down`, times `scale`) into a fast layer's weight once (an Fp8Linear or an Int8Linear, whose
    rotated weight takes the rotated change)."""
    w = layer.weight.float() * layer.scale[:, None]
    delta = float(scale) * (up.float().to(w.device) @ down.float().to(w.device))
    if isinstance(layer, Int8Linear):
        if layer.h is not None:
            delta = _rotate(delta, layer.h.float())
        w = w + delta
        s = (w.abs().amax(dim=1) / INT8_MAX).clamp(min=1e-12)
        layer.weight = torch.round(w / s[:, None]).clamp(-INT8_MAX, INT8_MAX).to(torch.int8)
        layer.scale = s
        return
    if not isinstance(layer, Fp8Linear):
        raise TypeError(f"merge_lora takes an Fp8Linear or an Int8Linear, not {type(layer).__name__}")
    w = w + delta
    s = _row_scale(w)
    layer.weight = (w / s[:, None]).clamp(-FP8_MAX, FP8_MAX).to(FP8)
    layer.scale = s


def load_fp8(path: str) -> dict[str, tuple[torch.Tensor, torch.Tensor, torch.Tensor | None]]:
    """The float8 layers of a safetensors file, memory-mapped: layer name → (weight, scale, bias or None)."""
    from safetensors import safe_open

    out: dict[str, tuple[Any, Any, Any]] = {}
    with safe_open(path, framework="pt") as f:
        keys = set(f.keys())
        for key in keys:
            if not key.endswith(".weight"):
                continue
            layer = key[: -len(".weight")]
            # weight_scale: current layout; scale_weight: the older "scaled fp8" files; scale: our own
            names = (f"{layer}.weight_scale", f"{layer}.scale_weight", f"{layer}.scale")
            scale_key = next((k for k in names if k in keys), None)
            if scale_key is None:
                continue
            weight = f.get_tensor(key)
            if weight.dtype != FP8:
                continue
            bias = f.get_tensor(f"{layer}.bias") if f"{layer}.bias" in keys else None
            out[layer] = (weight, f.get_tensor(scale_key), bias)
    return out


def fp8_layers(path: str, compute_dtype: torch.dtype = torch.bfloat16) -> dict[str, nn.Module]:
    """[`load_fp8`] made into layers, each following its `<layer>.comfy_quant` note where the file has one (ComfyUI's
    documented layout: JSON bytes; `full_precision_matrix_mult` keeps the layer in fp8 but multiplies in
    `compute_dtype`); the others as [`layer`] makes them for this GPU. Layer name → the layer to put in the model in place
    of its Linear."""
    import json

    from safetensors import safe_open

    notes: dict[str, dict] = {}
    with safe_open(path, framework="pt") as f:
        for key in f.keys():
            if key.endswith(".comfy_quant"):
                try:
                    notes[key[: -len(".comfy_quant")]] = json.loads(bytes(f.get_tensor(key).tolist()).decode())
                except (ValueError, UnicodeDecodeError):
                    pass
    out: dict[str, nn.Module] = {}
    for name, (w, s, b) in load_fp8(path).items():
        if notes.get(name, {}).get("full_precision_matrix_mult"):
            out[name] = Fp8Linear(w, s, b, compute_dtype, full_precision=True)
        else:
            out[name] = layer(w, s, b)  # fp8, or int8 on a card that multiplies only int8
    return out
