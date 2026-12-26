"""TorchMover's GPU memory handling, against a stand-in torch (no GPU)."""

from __future__ import annotations

import types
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

class _Mps:
    def __init__(self) -> None:
        self.emptied = 0

    def is_available(self) -> bool:
        return True

    def empty_cache(self) -> None:
        self.emptied += 1


class MacMoverTest(unittest.TestCase):
    """A Mac with Apple Silicon: no CUDA, and the GPU is torch's `mps`."""

    def setUp(self) -> None:
        self.mover = engine.TorchMover()
        self.torch = _Torch()
        self.torch.cuda.is_available = lambda: False
        self.torch.mps = _Mps()
        self.torch.backends = types.SimpleNamespace(mps=self.torch.mps)
        self.mover._torch = self.torch

    def test_a_part_goes_to_the_gpu_its_inputs_go_to(self) -> None:
        # Left in RAM, the first layer met its input on the GPU: "Placeholder storage has not been allocated on MPS".
        self.assertEqual(self.mover.to_gpu(_Part()).device, "mps")

    def test_a_parked_part_gives_its_gpu_memory_back(self) -> None:
        self.assertEqual(self.mover.to_ram(_Part()).device, "cpu")
        self.mover.collect()
        self.assertEqual(self.torch.mps.emptied, 1)


class FileBackedMoverTest(unittest.TestCase):
    """Parking a part whose weights came memory-mapped from its file points them back at those pages: no new RAM."""

    def setUp(self) -> None:
        import torch

        self.torch = torch
        self.mover = engine.TorchMover()
        self.mover._torch = torch  # real torch, no GPU limit set (the GPU may be busy)

    def test_to_ram_of_a_file_backed_part_allocates_no_copy(self) -> None:
        from ovs_engine import families

        import numpy as np

        torch = self.torch
        part = torch.nn.Linear(64, 32, bias=False)
        part.weight = torch.nn.Parameter(torch.from_numpy(np.random.rand(32, 64).astype("float32")))  # file pages
        self.assertTrue(families.mark_file_backed(part))
        ptr, value = part.weight.data_ptr(), part.weight.detach().clone()
        part.weight.data = part.weight.data.clone()  # stands in for the copy a GPU move leaves: not the file's pages
        self.mover.to_ram(part)
        self.assertEqual(part.weight.data_ptr(), ptr, "the weight points at its file pages again")
        self.assertTrue(torch.equal(part.weight, value))


class FileBackedIdentityTest(unittest.TestCase):
    """Masters follow the weight objects, not their names, and keep only what lives on the file's pages."""

    def setUp(self) -> None:
        import numpy as np
        import torch

        self.torch = torch
        self.mover = engine.TorchMover()
        self.mover._torch = torch
        self.part = torch.nn.Linear(64, 32)
        # The weight comes from a file map (not resizable, as torch.from_numpy gives); the bias is a private tensor.
        self.part.weight = torch.nn.Parameter(torch.from_numpy(np.random.rand(32, 64).astype("float32")))

    def test_only_file_pages_are_kept_and_the_rest_is_counted(self) -> None:
        from ovs_engine import families

        self.assertTrue(families.mark_file_backed(self.part))
        kept = [p is self.part.weight for p, _ in self.part._ovs_masters]
        self.assertEqual(kept, [True], "the bias is not on the file's pages")
        self.assertAlmostEqual(self.part._ovs_private_gb, 32 * 4 / 1024**3)

    def test_a_renamed_weight_is_restored(self) -> None:
        from ovs_engine import families

        model = self.torch.nn.Module()
        model.to_q = self.part
        families.mark_file_backed(model)
        ptr = self.part.weight.data_ptr()
        wrapper = self.torch.nn.Module()
        wrapper.base_layer = self.part  # what peft does to a layer it adds a LoRA to: to_q.weight is now
        model.to_q = wrapper  # to_q.base_layer.weight
        self.part.weight.data = self.part.weight.data.clone()  # moved away and back
        self.mover.to_ram(model)
        self.assertEqual(self.part.weight.data_ptr(), ptr, "restored by identity, whatever its name now")

    def test_a_replaced_weight_is_left_alone(self) -> None:
        from ovs_engine import families

        families.mark_file_backed(self.part)
        self.part.weight.data = self.torch.zeros(32, 16)  # a family changed it after load
        families.restore_file_backed(self.part)
        self.assertEqual(tuple(self.part.weight.shape), (32, 16))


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
