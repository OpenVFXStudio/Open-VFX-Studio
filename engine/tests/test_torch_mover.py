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

class FileBackedMoverTest(unittest.TestCase):
    """Parking a part whose weights came memory-mapped from its file points them back at those pages: no new RAM."""

    def setUp(self) -> None:
        import torch

        self.torch = torch
        self.mover = engine.TorchMover()
        self.mover._torch = torch  # real torch, no GPU limit set (the GPU may be busy)

    def test_to_ram_of_a_file_backed_part_allocates_no_copy(self) -> None:
        from ovs_engine import families

        torch = self.torch
        part = torch.nn.Linear(64, 32)
        self.assertTrue(families.mark_file_backed(part))
        masters = {n: t.data_ptr() for n, t in part._ovs_masters.items()}
        values = {n: t.clone() for n, t in part.state_dict().items()}
        part.to("meta")  # stands in for the GPU: the CPU storage is no longer the part's
        self.mover.to_ram(part)
        for name, t in part.state_dict().items():
            self.assertEqual(t.device.type, "cpu")
            self.assertEqual(t.data_ptr(), masters[name], f"{name} points at its file pages again")
            self.assertTrue(torch.equal(t, values[name]))


class _Limits:
    """torch.cuda as the limit set at first use sees it: 32 GB card, `free` GB free."""

    def __init__(self, free: float, reserved: float = 0.0) -> None:
        self.free = free
        self.reserved = reserved  # what torch already holds (its cache included)
        self.fraction: float | None = None

    def memory_reserved(self) -> int:
        return int(self.reserved * engine.GB)

    def is_available(self) -> bool:
        return True

    def mem_get_info(self) -> tuple[int, int]:
        return (int(self.free * engine.GB), 32 * engine.GB)

    def set_per_process_memory_fraction(self, f: float) -> None:
        self.fraction = f


class GpuLimitTest(unittest.TestCase):
    def limit(self, cap: float | None, free: float) -> float | None:
        cuda = _Limits(free)
        torch = _Torch()
        torch.cuda = cuda
        engine.TorchMover(cap)._limit(torch)
        return cuda.fraction

    def test_without_a_cap_torch_may_use_what_was_free_when_the_engine_started(self) -> None:
        # Past the card, the NVIDIA driver on Windows spills into system RAM instead of failing: MiniMax H3 took
        # 65-75 GB of RAM that way and the decode's own out-of-memory fallbacks never ran.
        self.assertAlmostEqual(self.limit(None, 30.0), (30.0 - engine.GPU_LIMIT_MARGIN_GB) / 32)

    def test_each_run_measures_again_counting_what_the_engine_holds(self) -> None:
        # A game open when the engine started held 12 GB: closed later, the next run may use that memory too.
        cuda = _Limits(18.0)
        torch = _Torch()
        torch.cuda = cuda
        mover = engine.TorchMover()
        mover._torch = torch
        mover._limit(torch)
        self.assertAlmostEqual(cuda.fraction, (18.0 - engine.GPU_LIMIT_MARGIN_GB) / 32)
        cuda.free, cuda.reserved = 24.0, 6.0  # the game is gone; the engine holds 6 GB of parts
        mover.refresh()
        self.assertAlmostEqual(cuda.fraction, (30.0 - engine.GPU_LIMIT_MARGIN_GB) / 32)

    def test_a_cap_wins_when_it_is_lower(self) -> None:
        self.assertAlmostEqual(self.limit(8.0, 30.0), 8.0 / 32)
        self.assertAlmostEqual(self.limit(31.0, 20.0), (20.0 - engine.GPU_LIMIT_MARGIN_GB) / 32)


if __name__ == "__main__":
    unittest.main()
