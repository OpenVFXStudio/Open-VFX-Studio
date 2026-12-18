"""The memory manager's choices: what goes to the GPU, what is parked in RAM, what is dropped."""

from __future__ import annotations

import unittest

from ovs_engine.memory import MemoryManager


class RecordingMover:
    """Records each move instead of moving tensors."""

    def __init__(self) -> None:
        self.calls: list[tuple[str, str]] = []

    def to_gpu(self, obj):
        self.calls.append(("to_gpu", obj))
        return obj

    def to_ram(self, obj):
        self.calls.append(("to_ram", obj))
        return obj

    def drop(self, obj) -> None:
        self.calls.append(("drop", obj))

    def offload(self, obj):
        self.calls.append(("offload", obj))
        return obj


def places(mm: MemoryManager) -> dict:
    return {p["key"]: p["place"] for p in mm.status()}


class FileBackedTest(unittest.TestCase):
    """A part read memory-mapped (a GGUF) parks back onto its file pages: no copy in RAM, so it does not count against
    the RAM ceiling and stays between runs instead of being dropped and read again (spec 2026-12-19-model-speed-design.md
    in ovs-dev)."""

    def test_a_parked_file_backed_part_does_not_count_against_the_ram_ceiling(self) -> None:
        mover = RecordingMover()
        mm = MemoryManager(vram_gb=30, ram_gb=10, device=mover)
        mm.add("encoder", "E", 18, "gpu", file_backed=True)
        mm.add("transformer", "T", 21, "ram", file_backed=True)
        mm.park(["encoder"])
        mm.need(["transformer"])
        self.assertEqual(places(mm), {"encoder": "ram", "transformer": "gpu"})
        self.assertNotIn(("drop", "E"), mover.calls)

    def test_an_offloaded_file_backed_part_counts_its_size(self) -> None:
        # Block offloading copies each block back from the GPU into fresh RAM: no longer the file's pages.
        mover = RecordingMover()
        mm = MemoryManager(vram_gb=6, ram_gb=20, device=mover)
        mm.add("transformer", "T", 16, "ram", file_backed=True)
        mm.offload("transformer")
        mm.add("encoder", "E", 9, "gpu")
        mm.park(["encoder"])
        self.assertIn(("drop", "T"), mover.calls, "16 + 9 GB pass the 20 GB ceiling: the part not asked for goes")

    def test_a_file_backed_parts_private_tensors_count(self) -> None:
        mover = RecordingMover()
        mm = MemoryManager(vram_gb=40, ram_gb=10, device=mover)
        mm.add("encoder", "E", 18, "gpu", file_backed=True, private_gb=1.5)
        mm.add("other", "O", 9, "gpu")
        mm.park(["encoder", "other"])
        self.assertNotIn(("drop", "O"), mover.calls, "1.5 + 9 GB: over 10, but both were asked to park")
        mm.add("third", "X", 9, "gpu")
        mm.park(["third"])
        self.assertIn(("drop", "O"), mover.calls)

    def test_a_private_copy_still_counts(self) -> None:
        mover = RecordingMover()
        mm = MemoryManager(vram_gb=30, ram_gb=10, device=mover)
        mm.add("encoder", "E", 18, "gpu")
        mm.add("transformer", "T", 21, "ram", file_backed=True)
        mm.park(["encoder"])
        mm.need(["transformer"])
        self.assertIn(("drop", "E"), mover.calls)


class MemoryManagerTest(unittest.TestCase):
    def test_room_for_a_new_model_drops_other_models_first_and_never_parks_them(self) -> None:
        # LTX-2.5 left 13 GB on the GPU and 10 GB parked; FLUX then loaded 30 GB into RAM on top and the PC hit 91% commit.
        mover = RecordingMover()
        mm = MemoryManager(vram_gb=30, ram_gb=16, device=mover)
        mm.add("ltx-te", "TE", 10, "ram")
        mm.add("ltx-tr", "TR", 13, "ram")
        mm.need(["ltx-tr"])
        mm.add("sam", "SAM", 1, "ram")  # small and recent: it may stay
        mover.calls.clear()
        mm.room(ram_gb=12, gpu_gb=25, protect=[])
        self.assertEqual(places(mm), {"sam": "ram"})
        self.assertEqual(sorted(mover.calls), [("drop", "TE"), ("drop", "TR")])

    def test_room_leaves_the_runs_own_parts_alone(self) -> None:
        mm = MemoryManager(vram_gb=30, ram_gb=16, device=RecordingMover())
        mm.add("mine", "M", 14, "ram")
        mm.room(ram_gb=12, gpu_gb=0, protect=["mine"])
        self.assertEqual(places(mm), {"mine": "ram"})

    def test_need_parks_least_recently_used(self) -> None:
        mover = RecordingMover()
        mm = MemoryManager(vram_gb=10, ram_gb=64, device=mover)
        mm.add("a", "A", 6, "ram")
        mm.need(["a"])
        mm.add("b", "B", 6, "ram")
        mm.need(["b"])
        self.assertEqual(places(mm), {"a": "ram", "b": "gpu"})
        self.assertEqual(mover.calls, [("to_gpu", "A"), ("to_ram", "A"), ("to_gpu", "B")])

    def test_need_parks_the_oldest_first(self) -> None:
        mover = RecordingMover()
        mm = MemoryManager(vram_gb=10, ram_gb=64, device=mover)
        for key in ("a", "b", "c"):
            mm.add(key, key.upper(), 3, "ram")
        mm.need(["a"])
        mm.need(["b"])
        mm.need(["c"])
        mm.need(["a"])  # a is used again: b is now the least recently used
        mm.add("d", "D", 3, "ram")
        mm.need(["d"])
        self.assertEqual(places(mm), {"a": "gpu", "b": "ram", "c": "gpu", "d": "gpu"})

    def test_never_parks_what_the_run_needs(self) -> None:
        mover = RecordingMover()
        mm = MemoryManager(vram_gb=12, ram_gb=64, device=mover)
        mm.add("enc", "ENC", 4, "gpu")
        mm.add("den", "DEN", 6, "gpu")
        mm.add("vae", "VAE", 2, "ram")
        mm.add("other", "OTHER", 3, "ram")
        mm.need(["enc", "den", "vae"])  # exactly the budget: all three, nothing parked
        self.assertEqual(places(mm), {"enc": "gpu", "den": "gpu", "vae": "gpu", "other": "ram"})
        self.assertNotIn("to_ram", [c[0] for c in mover.calls])
        self.assertNotIn("drop", [c[0] for c in mover.calls])

    def test_refuses_what_cannot_fit_even_with_everything_else_parked(self) -> None:
        mover = RecordingMover()
        mm = MemoryManager(vram_gb=10, ram_gb=64, device=mover)
        mm.add("enc", "ENC", 4, "gpu")
        mm.add("den", "DEN", 7, "ram")
        mm.add("vae", "VAE", 5, "ram")
        with self.assertRaisesRegex(RuntimeError, r"den, vae needs 12\.0 GB of GPU memory; OVS may use 10\.0 GB here"):
            mm.need(["den", "vae"])
        self.assertEqual(mover.calls, [])
        self.assertEqual(places(mm), {"enc": "gpu", "den": "ram", "vae": "ram"})

    def test_ram_ceiling_drops_oldest_parked(self) -> None:
        mover = RecordingMover()
        mm = MemoryManager(vram_gb=10, ram_gb=8, device=mover)
        for key in ("a", "b", "c"):
            mm.add(key, key.upper(), 6, "ram")
            mm.need([key])
        # a parked, then b parked: 12 GB parked > 8 → a (the oldest parked) is dropped.
        self.assertEqual(places(mm), {"b": "ram", "c": "gpu"})
        self.assertIn(("drop", "A"), mover.calls)
        self.assertNotIn(("drop", "B"), mover.calls)

    def test_ram_ceiling_keeps_what_the_run_keeps(self) -> None:
        mover = RecordingMover()
        mm = MemoryManager(vram_gb=10, ram_gb=4, device=mover)
        mm.add("enc", "ENC", 6, "ram")  # parked on purpose for this run (RAM first, moved in when used)
        mm.add("den", "DEN", 6, "ram")
        mm.need(["den"], keep=["enc"])
        self.assertEqual(places(mm), {"enc": "ram", "den": "gpu"})

    def test_park_all_moves_gpu_parts_to_ram(self) -> None:
        mover = RecordingMover()
        mm = MemoryManager(vram_gb=20, ram_gb=64, device=mover)
        mm.add("a", "A", 6, "gpu")
        mm.add("b", "B", 4, "gpu")
        mm.park_all()
        self.assertEqual(places(mm), {"a": "ram", "b": "ram"})

    def test_park_all_drops_past_the_ram_ceiling(self) -> None:
        mover = RecordingMover()
        mm = MemoryManager(vram_gb=20, ram_gb=7, device=mover)
        mm.add("old", "OLD", 6, "ram")
        mm.add("a", "A", 6, "gpu")
        mm.need(["a"])
        mm.park_all()
        self.assertEqual(places(mm), {"a": "ram"})
        self.assertIn(("drop", "OLD"), mover.calls)

    def test_drop_all(self) -> None:
        mover = RecordingMover()
        mm = MemoryManager(vram_gb=20, ram_gb=64, device=mover)
        mm.add("a", "A", 6, "gpu")
        mm.add("b", "B", 4, "ram")
        mm.drop_all()
        self.assertEqual(mm.status(), [])
        self.assertCountEqual([c for c in mover.calls if c[0] == "drop"], [("drop", "A"), ("drop", "B")])

    def test_status_reports_place_and_size(self) -> None:
        mm = MemoryManager(vram_gb=20, ram_gb=64, device=RecordingMover())
        mm.add(("fam", "transformer", "bf16"), object(), 12.5, "gpu")
        mm.add(("fam", "vae", "bf16"), object(), 0.5, "ram")
        status = sorted(mm.status(), key=lambda p: p["gb"])
        self.assertEqual(
            status,
            [
                {"key": ("fam", "vae", "bf16"), "place": "ram", "gb": 0.5},
                {"key": ("fam", "transformer", "bf16"), "place": "gpu", "gb": 12.5},
            ],
        )
        self.assertEqual(mm.gpu_gb(), 12.5)

    def test_need_of_an_unknown_part_fails(self) -> None:
        mm = MemoryManager(vram_gb=20, ram_gb=64, device=RecordingMover())
        with self.assertRaises(KeyError):
            mm.need(["nope"])

    def test_park_moves_only_the_named_parts_to_ram(self) -> None:
        mover = RecordingMover()
        mm = MemoryManager(vram_gb=20, ram_gb=64, device=mover)
        mm.add("enc", "ENC", 4, "gpu")
        mm.add("den", "DEN", 6, "gpu")
        mm.add("vae", "VAE", 1, "ram")
        mm.park(["enc", "vae"])  # vae is already in RAM: nothing to move
        self.assertEqual(places(mm), {"enc": "ram", "den": "gpu", "vae": "ram"})
        self.assertEqual(mover.calls, [("to_ram", "ENC")])

    def test_offload_parks_a_gpu_part_then_offloads_it_once(self) -> None:
        mover = RecordingMover()
        mm = MemoryManager(vram_gb=20, ram_gb=64, device=mover)
        mm.add("den", "DEN", 12, "gpu")
        mm.offload("den")
        mm.offload("den")  # already offloaded: nothing happens
        self.assertEqual(mover.calls, [("to_ram", "DEN"), ("offload", "DEN")])
        self.assertEqual(places(mm), {"den": "ram"})  # accounted as RAM-resident
        self.assertEqual(mm.gpu_gb(), 0)
        self.assertTrue(mm.offloaded("den"))

    def test_an_offloaded_part_is_not_moved_to_the_gpu(self) -> None:
        mover = RecordingMover()
        mm = MemoryManager(vram_gb=20, ram_gb=64, device=mover)
        mm.add("den", "DEN", 6, "ram")
        mm.offload("den")
        with self.assertRaisesRegex(RuntimeError, "offloaded"):
            mm.need(["den"])
        self.assertEqual(mover.calls, [("offload", "DEN")])

    def test_an_offloaded_part_counts_against_the_ram_ceiling(self) -> None:
        mover = RecordingMover()
        mm = MemoryManager(vram_gb=20, ram_gb=8, device=mover)
        mm.add("den", "DEN", 6, "ram")
        mm.offload("den")
        mm.add("enc", "ENC", 4, "gpu")
        mm.park_all()  # 6 + 4 parked > 8: the older one goes
        self.assertEqual(places(mm), {"enc": "ram"})
        self.assertIn(("drop", "DEN"), mover.calls)

    def test_drop_forgets_one_part(self) -> None:
        mover = RecordingMover()
        mm = MemoryManager(vram_gb=20, ram_gb=64, device=mover)
        mm.add("a", "A", 6, "gpu")
        mm.add("b", "B", 4, "ram")
        mm.drop("a")
        self.assertEqual(places(mm), {"b": "ram"})
        self.assertEqual(mover.calls, [("drop", "A")])


if __name__ == "__main__":
    unittest.main()
