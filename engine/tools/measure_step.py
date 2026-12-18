"""Measures where a big model's step time goes on this GPU (spec 2026-12-19-model-speed-design.md in ovs-dev): one
attention call and one Linear at the model's size, in every way the engine can run them. Not part of the engine
package; run it with the engine's Python when the GPU is idle:

    python -s engine/tools/measure_step.py attention --heads 56 --dim 128 --tokens 28600
    python -s engine/tools/measure_step.py linear --tokens 28600 --gguf <file.gguf> [--tensor <name>]

`linear` takes a Q6_K (or other) weight from the GGUF, read memory-mapped, and times: unpacking it as diffusers' GGUF
layer does on every call plus the bf16 multiply; the bf16 multiply alone; the engine's fp8 layer; its int8 layer.
"""

from __future__ import annotations

import argparse
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))  # ovs_engine, from engine/


def timed(fn, warm: int = 2, runs: int = 5) -> float:
    import torch

    for _ in range(warm):
        fn()
    torch.cuda.synchronize()
    start = time.perf_counter()
    for _ in range(runs):
        fn()
    torch.cuda.synchronize()
    return (time.perf_counter() - start) / runs


def attention(heads: int, dim: int, tokens: int) -> None:
    from ovs_engine import attention as attn

    print(f"attention: {heads} heads x {dim}, {tokens} tokens, bfloat16")
    for backend in attn.CANDIDATES:
        try:
            s = attn._torch_timer(backend, heads, dim, tokens)
            print(f"  {backend:<20} {s * 1000:9.1f} ms")
        except Exception as e:  # noqa: BLE001
            print(f"  {backend:<20} cannot run here: {str(e).splitlines()[0][:100]}")


def linear(tokens: int, gguf_path: str, tensor: str | None) -> None:
    import gguf
    import torch
    from diffusers.quantizers.gguf.utils import GGUFParameter, dequantize_gguf_tensor

    from ovs_engine import fastlinear

    reader = gguf.GGUFReader(gguf_path)
    plain = {gguf.GGMLQuantizationType.F32, gguf.GGMLQuantizationType.F16, gguf.GGMLQuantizationType.BF16}
    candidates = [t for t in reader.tensors if t.tensor_type not in plain and len(t.shape) == 2]
    if tensor:
        candidates = [t for t in candidates if t.name == tensor]
    if not candidates:
        raise SystemExit("no quantized 2-D tensor found")
    t = max(candidates, key=lambda t: int(t.n_elements))
    raw = GGUFParameter(torch.from_numpy(t.data).to("cuda"), quant_type=t.tensor_type)
    w = dequantize_gguf_tensor(raw).to(torch.bfloat16)
    out_f, in_f = w.shape
    print(f"linear: {t.name} {t.tensor_type.name} [{out_f} x {in_f}], {tokens} tokens")
    x = torch.randn(tokens, in_f, device="cuda", dtype=torch.bfloat16)
    lin = torch.nn.Linear(in_f, out_f, bias=False, device="cuda", dtype=torch.bfloat16)
    lin.weight.data = w
    rows = [
        ("GGUF unpack + bf16", lambda: torch.nn.functional.linear(x, dequantize_gguf_tensor(raw).to(torch.bfloat16))),
        ("GGUF unpack alone", lambda: dequantize_gguf_tensor(raw)),
        ("bf16", lambda: lin(x)),
    ]
    fp8 = fastlinear.Fp8Linear.from_linear(lin)
    rows.append(("fp8 layer", lambda: fp8(x)))
    int8 = fastlinear.Int8Linear.from_linear(lin).to("cuda")
    rows.append(("int8 layer", lambda: int8(x)))
    for name, fn in rows:
        try:
            s = timed(fn)
            print(f"  {name:<20} {s * 1000:9.1f} ms")
        except Exception as e:  # noqa: BLE001
            print(f"  {name:<20} cannot run here: {str(e).splitlines()[0][:100]}")
    print(f"  fp8 multiplied natively: {fp8.last_fast}; int8 natively: {int8.last_fast}")


def main() -> None:
    p = argparse.ArgumentParser()
    sub = p.add_subparsers(dest="what", required=True)
    a = sub.add_parser("attention")
    a.add_argument("--heads", type=int, required=True)
    a.add_argument("--dim", type=int, required=True)
    a.add_argument("--tokens", type=int, required=True)
    lin = sub.add_parser("linear")
    lin.add_argument("--tokens", type=int, required=True)
    lin.add_argument("--gguf", required=True)
    lin.add_argument("--tensor")
    args = p.parse_args()
    import torch

    if not torch.cuda.is_available():
        raise SystemExit("needs an NVIDIA GPU")
    print(f"{torch.cuda.get_device_name()}, torch {torch.__version__}")
    if args.what == "attention":
        attention(args.heads, args.dim, args.tokens)
    else:
        linear(args.tokens, args.gguf, args.tensor)


if __name__ == "__main__":
    main()
