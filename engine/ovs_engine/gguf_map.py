"""GGUF files read memory-mapped.

diffusers' `load_gguf_checkpoint` copies every tensor of the file into RAM (`tensor.data.copy()`): an 18 GB text encoder
took 35 GB of RAM while it loaded, and with two such parts a 64 GB PC ran out. `load` builds the same state dict from
views of the memory-mapped file instead, so a weight takes RAM only once it is moved (to the GPU, or parked), and the
pages Windows reads can be dropped again without the page file. `install` points diffusers at it, so `from_single_file`
and families that call diffusers' loader themselves both get it; the engine installs it before it loads a part.

The tensors are read-only views: nothing in diffusers' loading writes into a checkpoint's tensors in place (a write would
fail on the read-only map).
"""

from __future__ import annotations

import warnings
from typing import Any


def load(gguf_checkpoint_path: Any, return_tensors: bool = False) -> dict:
    """diffusers' `load_gguf_checkpoint`, without the copy (same arguments, same state dict)."""
    import gguf
    import torch
    from diffusers.quantizers.gguf.utils import SUPPORTED_GGUF_QUANT_TYPES, GGUFParameter

    plain = (gguf.GGMLQuantizationType.F32, gguf.GGMLQuantizationType.F16)
    out: dict = {}
    with warnings.catch_warnings():
        warnings.simplefilter("ignore", UserWarning)  # "the given NumPy array is not writable": it is never written
        for t in gguf.GGUFReader(str(gguf_checkpoint_path)).tensors:
            q = t.tensor_type
            if q not in plain and q not in SUPPORTED_GGUF_QUANT_TYPES:
                raise ValueError(f"{t.name} has a quantization type ({q}) that diffusers does not support")
            w = torch.from_numpy(t.data)
            out[t.name] = w if q in plain else GGUFParameter(w, quant_type=q)
    return out


def install() -> None:
    """diffusers' GGUF loader becomes `load` (for the rest of this process)."""
    import diffusers.models.model_loading_utils as mlu

    mlu.load_gguf_checkpoint = load
