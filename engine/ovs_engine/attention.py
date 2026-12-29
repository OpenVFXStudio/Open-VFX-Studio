"""Picks the fastest attention kernel PyTorch offers on this PC for a model's attention shape (spec
2026-12-19-model-speed-design.md in ovs-dev).

PyTorch on Windows has no flash attention, so its default choice may land on a slower kernel than one it does have
(cuDNN's, or the memory-efficient one). `pick` times each candidate once for a (GPU, torch, heads, head size, token
bucket) and remembers the answer in a JSON file; `apply` sets it on a diffusers model, falling back to the default on
any error. A family calls `report.attention(part, tokens)`, which does both.
"""

from __future__ import annotations

import contextlib
import json
import sys
from pathlib import Path
from typing import Any, Callable, Iterator

from ovs_engine.util import device_of

# diffusers' backend names (models/attention_dispatch.py): PyTorch's own kernels, no extra package.
CANDIDATES = ("_native_cudnn", "_native_efficient", "native")
NATIVE = "native"
# Attention takes four times as long at twice the length: past this one the race costs minutes (200 s at 65,536 tokens on an
# RTX 5090) and the kernels keep their order.
LONGEST_TIMED = 16384
WARM = 2
TIMED = 3

Timer = Callable[[str, int, int, int], float]


def bucket(tokens: int) -> int:
    """The next power of two at or above `tokens`, [`LONGEST_TIMED`] at most: close sequence lengths share one answer."""
    n = 1
    while n < min(LONGEST_TIMED, max(1, int(tokens))):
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


# How many scores (rows × columns, for every head) attention works out at a time in pieces. 8 million are 32 MB in full
# precision; pieces four times as large were no quicker for SAM 2 on an M1 Pro.
PIECE = 8_000_000


@contextlib.contextmanager
def in_pieces(scores: int = PIECE) -> Iterator[None]:
    """Meanwhile PyTorch's attention goes through its queries a part at a time, `scores` scores each; the answer is the
    same. For a Mac: there PyTorch prepares attention anew for every size it meets and keeps the working memory of each,
    a table of all the scores, until the program ends. A mask or a causal order is left whole."""
    import torch
    import torch.nn.functional as F

    whole = F.scaled_dot_product_attention

    def attend(query, key, value, attn_mask=None, dropout_p=0.0, is_causal=False, **kw):
        rows = max(1, scores // max(1, query.shape[:-2].numel() * key.shape[-2]))
        if attn_mask is not None or is_causal or query.shape[-2] <= rows:
            return whole(query, key, value, attn_mask=attn_mask, dropout_p=dropout_p, is_causal=is_causal, **kw)
        return torch.cat([whole(q, key, value, dropout_p=dropout_p, **kw) for q in query.split(rows, dim=-2)], dim=-2)

    F.scaled_dot_product_attention = attend
    try:
        yield
    finally:
        F.scaled_dot_product_attention = whole


def for_the_gpu() -> contextlib.AbstractContextManager:
    """How a model whose parts are loaded computes attention on this PC's GPU: on a Mac in pieces, elsewhere as PyTorch
    does. Whole, a picture of 1024×1024 (4,160 tokens, 30 heads) kept 7.3 GB for one size on an M1 Pro; in pieces of this
    many scores 0.5 GB, at the same speed."""
    torch = sys.modules.get("torch")
    return in_pieces(4 * PIECE) if torch and device_of(torch) == "mps" else contextlib.nullcontext()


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
