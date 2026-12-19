"""Picks the fastest attention kernel PyTorch offers on this PC for a model's attention shape (spec
2026-12-19-model-speed-design.md in ovs-dev).

PyTorch on Windows has no flash attention, so its default choice may land on a slower kernel than one it does have
(cuDNN's, or the memory-efficient one). `pick` times each candidate once for a (GPU, torch, heads, head size, token
bucket) and remembers the answer in a JSON file; `apply` sets it on a diffusers model, falling back to the default on
any error. A family calls `report.attention(part, tokens)`, which does both.
"""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any, Callable

# diffusers' backend names (models/attention_dispatch.py): PyTorch's own kernels, no extra package.
CANDIDATES = ("_native_cudnn", "_native_efficient", "native")
NATIVE = "native"
WARM = 2
TIMED = 3

Timer = Callable[[str, int, int, int], float]


def bucket(tokens: int) -> int:
    """The next power of two at or above `tokens`: close sequence lengths share one answer."""
    n = 1
    while n < max(1, int(tokens)):
        n *= 2
    return n


def pick(
    heads: int,
    dim: int,
    tokens: int,
    cache: Path,
    timer: Timer | None = None,
    gpu: str | None = None,
    torch_version: str | None = None,
) -> str:
    """The fastest of [`CANDIDATES`] for attention over `tokens` tokens of `heads` heads of size `dim`, timed once and
    remembered in `cache`. A candidate that raises is skipped; when all do, "native"."""
    if gpu is None or torch_version is None:
        import torch

        gpu = gpu or (torch.cuda.get_device_name() if torch.cuda.is_available() else "cpu")
        torch_version = torch_version or torch.__version__
    key = f"{gpu}|{torch_version}|{heads}x{dim}x{bucket(tokens)}"
    known = _read(cache)
    if isinstance(known.get(key), str):
        return known[key]
    time_one = timer or _torch_timer
    best, best_s = NATIVE, float("inf")
    timed, busy = 0, False
    for backend in CANDIDATES:
        try:
            s = float(time_one(backend, heads, dim, bucket(tokens)))
        except Exception as e:  # noqa: BLE001 - a kernel this GPU or torch cannot run is simply not a candidate
            busy = busy or _out_of_memory(e)
            continue
        timed += 1
        if s < best_s:
            best, best_s = backend, s
    if timed == 0 or busy:
        return best  # nothing ran, or a full GPU cut the race short: timed again next time
    known[key] = best
    try:
        cache.parent.mkdir(parents=True, exist_ok=True)
        cache.write_text(json.dumps(known, indent=1), encoding="utf-8")
    except OSError:
        pass  # not remembered: timed again next time
    return best


def _out_of_memory(e: BaseException) -> bool:
    """Whether `e` is the GPU being full (torch.OutOfMemoryError), which says nothing about the kernel."""
    return type(e).__name__ == "OutOfMemoryError" or "out of memory" in str(e).lower()


def apply(module: Any, backend: str) -> str:
    """Sets `backend` on a diffusers model (`set_attention_backend`); "native" when it cannot. Returns the one in use."""
    setter = getattr(module, "set_attention_backend", None)
    if not callable(setter):
        return NATIVE
    try:
        setter(backend)
        return backend
    except Exception:  # noqa: BLE001 - an unavailable backend: the default
        try:
            setter(NATIVE)
        except Exception:  # noqa: BLE001
            pass
        return NATIVE


def _read(cache: Path) -> dict:
    try:
        data = json.loads(cache.read_text(encoding="utf-8"))
        return data if isinstance(data, dict) else {}
    except (OSError, ValueError):
        return {}


def _torch_timer(backend: str, heads: int, dim: int, tokens: int) -> float:
    """Seconds per attention call with `backend`, bfloat16 on the GPU ([`WARM`] calls first, the mean of [`TIMED`])."""
    import time

    import torch
    import torch.nn.functional as F
    from torch.nn.attention import SDPBackend, sdpa_kernel

    if not torch.cuda.is_available():
        raise RuntimeError("no CUDA")
    q, k, v = (torch.randn(1, heads, tokens, dim, device="cuda", dtype=torch.bfloat16) for _ in range(3))
    kernel = {"_native_cudnn": SDPBackend.CUDNN_ATTENTION, "_native_efficient": SDPBackend.EFFICIENT_ATTENTION}.get(backend)

    def call() -> None:
        if kernel is None:
            F.scaled_dot_product_attention(q, k, v)
        else:
            with sdpa_kernel(kernel):
                F.scaled_dot_product_attention(q, k, v)

    try:
        for _ in range(WARM):
            call()
        torch.cuda.synchronize()
        start = time.perf_counter()
        for _ in range(TIMED):
            call()
        torch.cuda.synchronize()
        return (time.perf_counter() - start) / TIMED
    finally:
        del q, k, v
        torch.cuda.empty_cache()
