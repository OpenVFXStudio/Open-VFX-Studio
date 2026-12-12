"""TorchMover's GPU memory handling, against a stand-in torch (no GPU)."""

from __future__ import annotations

import unittest

from ovs_engine import engine


class _Cuda:
    def __init__(self) -> None:
        self.emptied = 0

    def is_available(self) -> bool:
        return True

    def empty_cache(self) -> None:
        self.emptied += 1

    def mem_get_info(self) -> tuple[int, int]:
        return (8 * engine.GB, 32 * engine.GB)


class _Torch:
    def __init__(self) -> None:
        self.cuda = _Cuda()


class _Part:
    def __init__(self) -> None:
        self.device = "cuda"

    def to(self, device: str) -> "_Part":
        self.device = device
        return self


class TorchMoverTest(unittest.TestCase):
    def setUp(self) -> None:
        self.mover = engine.TorchMover()
        self.torch = _Torch()
        self.mover._torch = self.torch  # as if torch were loaded

    def test_parking_gives_the_freed_gpu_memory_back(self) -> None:
        # A parked part's VRAM stays in torch's cache until it is emptied: another process (SAM, a render) could not
        # use it, and the engine's free VRAM would read as if the part were still there.
        part = self.mover.to_ram(_Part())
        self.assertEqual(part.device, "cpu")
        self.mover.collect()
        self.assertEqual(self.torch.cuda.emptied, 1)

    def test_collect_with_nothing_moved_leaves_the_cache_alone(self) -> None:
        # Between runs the cache stays warm: emptying it on every status read would slow the next run.
        self.mover.collect()
        self.mover.free_vram_gb()
        self.assertEqual(self.torch.cuda.emptied, 0)


if __name__ == "__main__":
    unittest.main()
