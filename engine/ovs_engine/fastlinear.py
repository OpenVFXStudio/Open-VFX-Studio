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
# Layers kept as they are: the model's first and last projections, embeddings and norms (small, and the most
# sensitive to rounding).
SKIP = ("proj_in", "proj_out", "norm", "embed")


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
                 compute_dtype: torch.dtype = torch.bfloat16) -> None:
        super().__init__()
        if weight.dtype != FP8:
            raise ValueError(f"an Fp8Linear's weight is float8_e4m3fn, not {weight.dtype}")
        out_features, in_features = weight.shape
        scale = scale.float().reshape(-1)
        if scale.numel() == 1:
            scale = scale.expand(out_features).contiguous()
        self.in_features, self.out_features = in_features, out_features
        self.compute_dtype = compute_dtype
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
        if x2.is_cuda and x2.shape[0] > 0 and shape_ok(self.in_features, self.out_features) and native("fp8"):
            out = _fp8_mm(x2, self.weight, self.scale, self.compute_dtype)
            if self.bias is not None:
                out = out + self.bias
            self.last_fast = True
        else:
            bias = None if self.bias is None else self.bias.to(self.compute_dtype)
            out = F.linear(x2.to(self.compute_dtype), self.unpacked().to(x2.device), bias)
            self.last_fast = False
        return out.reshape(*lead, self.out_features)

    def extra_repr(self) -> str:
        return f"in_features={self.in_features}, out_features={self.out_features}, fp8"


# Whether torch's fp8 kernel on this GPU takes a scale per row of each input ("rowwise"); None until tried.
_ROWWISE: bool | None = None


def _fp8_mm(x: torch.Tensor, weight: torch.Tensor, w_scale: torch.Tensor, out_dtype: torch.dtype) -> torch.Tensor:
    """`x @ (weight * w_scale).T` with both sides in fp8: each input row scaled to fp8's range."""
    global _ROWWISE
    a_scale = (x.abs().amax(dim=1, keepdim=True).float() / FP8_MAX).clamp(min=1e-12)
    a8 = (x.float() / a_scale).clamp(-FP8_MAX, FP8_MAX).to(FP8)
    b = weight.t()  # column-major, as the kernel wants
    if _ROWWISE is not False:
        try:
            out = torch._scaled_mm(a8, b, scale_a=a_scale, scale_b=w_scale.view(1, -1), out_dtype=out_dtype)
            _ROWWISE = True
            return out
        except RuntimeError:
            _ROWWISE = False
    # Scales of one for the kernel, then each output scaled by its row's and column's own: the same product.
    one = torch.ones((), device=x.device, dtype=torch.float32)
    out = torch._scaled_mm(a8, b, scale_a=one, scale_b=one, out_dtype=torch.float32)
    return (out * a_scale * w_scale.view(1, -1)).to(out_dtype)


def quantize(module: nn.Module, fmt: str, skip: tuple[str, ...] = SKIP) -> int:
    """Replaces `module`'s Linear layers (but those whose name holds one of `skip`) with `fmt` layers; the count."""
    if fmt != "fp8":
        raise ValueError(f"no fast layer for {fmt!r}")
    done = 0
    for name, parent in list(module.named_modules()):
        for child_name, child in list(parent.named_children()):
            full = f"{name}.{child_name}" if name else child_name
            if isinstance(child, nn.Linear) and not any(s in full for s in skip):
                setattr(parent, child_name, Fp8Linear.from_linear(child))
                done += 1
    return done


def merge_lora(layer: Fp8Linear, down: torch.Tensor, up: torch.Tensor, scale: float) -> None:
    """Folds a LoRA (`up @ down`, times `scale`) into `layer`'s weight once."""
    w = layer.weight.float() * layer.scale[:, None]
    w = w + float(scale) * (up.float().to(w.device) @ down.float().to(w.device))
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
            scale_key = next((k for k in (f"{layer}.weight_scale", f"{layer}.scale") if k in keys), None)
            if scale_key is None:
                continue
            weight = f.get_tensor(key)
            if weight.dtype != FP8:
                continue
            bias = f.get_tensor(f"{layer}.bias") if f"{layer}.bias" in keys else None
            out[layer] = (weight, f.get_tensor(scale_key), bias)
    return out
