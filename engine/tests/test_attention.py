"""The attention picker: the fastest kernel PyTorch has on this PC, timed once per GPU, torch and shape, then remembered
(spec 2026-12-19-model-speed-design.md in ovs-dev). Windows PyTorch has no flash attention, so the library default may
not be the fastest one left."""

from __future__ import annotations

import importlib.util
import shutil
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from ovs_engine import attention


def timer_of(times: dict):
    """A timer that answers from `times` (a backend → seconds; an exception instance is raised) and counts calls."""
    calls: list[str] = []

    def timer(backend: str, heads: int, dim: int, tokens: int) -> float:
        calls.append(backend)
        t = times[backend]
        if isinstance(t, BaseException):
            raise t
        return t

    return timer, calls


class Settable:
    """A model with diffusers' set_attention_backend; `refuse` lists the backends it raises for."""

    def __init__(self, refuse=()) -> None:
        self.backend = None
        self.refuse = set(refuse)

    def set_attention_backend(self, backend: str) -> None:
        if backend in self.refuse:
            raise ValueError(f"{backend} is not available")
        self.backend = backend


class PickTest(unittest.TestCase):
    def setUp(self) -> None:
        self.dir = Path(tempfile.mkdtemp(prefix="ovs attention 어텐션 "))
        self.addCleanup(shutil.rmtree, self.dir, True)
        self.cache = self.dir / "cache" / "attention.json"

    def pick(self, timer, gpu="RTX 5090", torch="2.11.0+cu128", tokens=28600) -> str:
        return attention.pick(56, 128, tokens, self.cache, timer=timer, gpu=gpu, torch_version=torch)

    def test_pick_takes_the_fastest_and_remembers_it(self) -> None:
        timer, calls = timer_of({"_native_cudnn": 2.0, "_native_efficient": 1.0, "native": 3.0})
        self.assertEqual(self.pick(timer), "_native_efficient")
        self.assertEqual(sorted(calls), ["_native_cudnn", "_native_efficient", "native"])
        again, again_calls = timer_of({})
        self.assertEqual(self.pick(again), "_native_efficient")
        self.assertEqual(again_calls, [], "remembered: nothing timed again")
        self.assertTrue(self.cache.exists())

    def test_a_close_shape_shares_the_answer(self) -> None:
        timer, _ = timer_of({"_native_cudnn": 1.0, "_native_efficient": 2.0, "native": 3.0})
        self.pick(timer, tokens=9000)
        again, calls = timer_of({})
        self.assertEqual(self.pick(again, tokens=15000), "_native_cudnn")  # both under 16384
        self.assertEqual(calls, [])

    def test_a_long_shape_is_timed_at_a_shorter_length(self) -> None:
        # The race at 65,536 tokens took 200 s of a first video on an RTX 5090, with the winner it has at 16,384.
        lengths = []

        def timer(backend: str, heads: int, dim: int, tokens: int) -> float:
            lengths.append(tokens)
            return 0.1

        attention.pick(56, 128, 66566, self.cache, timer=timer, gpu="G", torch_version="2")
        self.assertEqual(set(lengths), {16384})
        attention.pick(56, 128, 15000, self.cache, timer=timer, gpu="G", torch_version="2")
        self.assertEqual(len(lengths), 3, "one answer for every length from there up")

    def test_a_backend_that_raises_is_skipped(self) -> None:
        timer, _ = timer_of({"_native_cudnn": RuntimeError("no cuDNN attention"), "_native_efficient": 5.0, "native": 4.0})
        self.assertEqual(self.pick(timer), "native")

    def test_every_backend_failing_leaves_native(self) -> None:
        boom = RuntimeError("no GPU")
        timer, _ = timer_of({"_native_cudnn": boom, "_native_efficient": boom, "native": boom})
        self.assertEqual(self.pick(timer), "native")

    def test_a_pick_where_nothing_ran_is_not_remembered(self) -> None:
        boom = RuntimeError("no GPU")
        timer, _ = timer_of({"_native_cudnn": boom, "_native_efficient": boom, "native": boom})
        self.pick(timer)
        again, calls = timer_of({"_native_cudnn": 2.0, "_native_efficient": 1.0, "native": 3.0})
        self.assertEqual(self.pick(again), "_native_efficient")
        self.assertEqual(len(calls), 3, "timed again: the failed pick was not kept")

    def test_a_pick_cut_short_by_a_full_gpu_is_not_remembered(self) -> None:
        class OutOfMemoryError(RuntimeError):  # torch.OutOfMemoryError's name; the GPU was busy, not the kernel bad
            pass

        full = OutOfMemoryError("CUDA out of memory. Tried to allocate 2.00 GiB")
        timer, _ = timer_of({"_native_cudnn": full, "_native_efficient": 5.0, "native": 4.0})
        self.assertEqual(self.pick(timer), "native")
        again, calls = timer_of({"_native_cudnn": 1.0, "_native_efficient": 5.0, "native": 4.0})
        self.assertEqual(self.pick(again), "_native_cudnn")
        self.assertEqual(len(calls), 3)

    def test_a_kernel_this_gpu_cannot_run_is_remembered_as_skipped(self) -> None:
        timer, _ = timer_of({"_native_cudnn": RuntimeError("no cuDNN attention"), "_native_efficient": 5.0, "native": 4.0})
        self.pick(timer)
        again, calls = timer_of({})
        self.assertEqual(self.pick(again), "native")
        self.assertEqual(calls, [])

    def test_cache_is_per_gpu_and_torch_version(self) -> None:
        timer, _ = timer_of({"_native_cudnn": 2.0, "_native_efficient": 1.0, "native": 3.0})
        self.pick(timer)
        other_gpu, calls = timer_of({"_native_cudnn": 1.0, "_native_efficient": 2.0, "native": 3.0})
        self.assertEqual(self.pick(other_gpu, gpu="RTX 4090"), "_native_cudnn")
        self.assertEqual(len(calls), 3)
        new_torch, calls = timer_of({"_native_cudnn": 3.0, "_native_efficient": 2.0, "native": 1.0})
        self.assertEqual(self.pick(new_torch, torch="2.12.0+cu130"), "native")
        self.assertEqual(len(calls), 3)

    def test_a_broken_cache_file_is_timed_again(self) -> None:
        self.cache.parent.mkdir(parents=True)
        self.cache.write_text("{not json", encoding="utf-8")
        timer, _ = timer_of({"_native_cudnn": 2.0, "_native_efficient": 1.0, "native": 3.0})
        self.assertEqual(self.pick(timer), "_native_efficient")


class ApplyTest(unittest.TestCase):
    def test_apply_sets_the_backend(self) -> None:
        m = Settable()
        self.assertEqual(attention.apply(m, "_native_cudnn"), "_native_cudnn")
        self.assertEqual(m.backend, "_native_cudnn")

    def test_apply_falls_back_to_native_when_set_fails(self) -> None:
        m = Settable(refuse={"_native_cudnn"})
        self.assertEqual(attention.apply(m, "_native_cudnn"), "native")
        self.assertEqual(m.backend, "native")

    def test_a_model_without_backends_keeps_its_own(self) -> None:
        self.assertEqual(attention.apply(object(), "_native_cudnn"), "native")


class ReportAttentionTest(unittest.TestCase):
    """`report.attention(part, tokens)`: the part's own heads and head size, the pick, set on the part, said in the log."""

    def report_with(self, part_obj):
        import threading
        import types

        from ovs_engine import engine

        said: list[dict] = []
        fake = types.SimpleNamespace(say=lambda **kw: said.append(kw), part=lambda report, name: part_obj)
        return engine.Report(fake, "r1", threading.Event()), said

    def test_the_parts_shape_is_timed_and_its_backend_set(self) -> None:
        from unittest import mock

        part = Settable()
        part.config = {"num_attention_heads": 56, "attention_head_dim": 128}
        report, said = self.report_with(part)
        with mock.patch.object(attention, "pick", return_value="_native_cudnn") as picked:
            self.assertEqual(report.attention("transformer", 28600), "_native_cudnn")
        self.assertEqual(picked.call_args.args[:3], (56, 128, 28600))
        self.assertEqual(part.backend, "_native_cudnn")
        self.assertIn({"id": "r1", "message": "Attention: _native_cudnn"}, said)

    def test_a_part_without_an_attention_shape_keeps_its_own(self) -> None:
        from unittest import mock

        report, _ = self.report_with(Settable())
        with mock.patch.object(attention, "pick", side_effect=AssertionError("nothing to time")):
            self.assertEqual(report.attention("vae", 1000), "native")


@unittest.skipUnless(importlib.util.find_spec("torch"), "needs torch")
class InPieces(unittest.TestCase):
    """On a Mac, attention over many tokens is worked out a part at a time (`attention.in_pieces`)."""

    def ask(self, q, k, v, **kw):
        """What the pieces give, what the whole gives, and how many rows each call worked on."""
        import torch.nn.functional as F

        real, rows = F.scaled_dot_product_attention, []

        def watched(q, *a, **kw):
            rows.append(q.shape[-2])
            return real(q, *a, **kw)

        with mock.patch.object(F, "scaled_dot_product_attention", watched):
            with attention.in_pieces(1000):
                got = F.scaled_dot_product_attention(q, k, v, **kw)
            self.assertIs(F.scaled_dot_product_attention, watched, "put back afterwards")
        return got, real(q, k, v, **kw), rows

    def test_a_large_one_is_split_and_says_the_same(self):
        import torch

        q, k = torch.randn(1, 2, 50, 8), torch.randn(1, 2, 100, 8)
        got, whole, rows = self.ask(q, k, k)
        self.assertEqual(rows, [5] * 10, "1,000 scores at a time: 5 rows of 100 for each of the two heads")
        torch.testing.assert_close(got, whole)

    def test_more_scores_than_allowed_in_one_row_still_go_row_by_row(self):
        import torch

        q, k = torch.randn(1, 1, 3, 8), torch.randn(1, 1, 5000, 8)
        got, whole, rows = self.ask(q, k, k)
        self.assertEqual(rows, [1, 1, 1])
        torch.testing.assert_close(got, whole)

    def test_a_small_one_and_one_with_a_mask_stay_whole(self):
        import torch

        q = torch.randn(1, 1, 10, 8)
        self.assertEqual(self.ask(q, q, q)[2], [10])
        q = torch.randn(1, 1, 60, 8)
        got, whole, rows = self.ask(q, q, q, is_causal=True)
        self.assertEqual(rows, [60])
        torch.testing.assert_close(got, whole)
        self.assertEqual(self.ask(q, q, q, attn_mask=torch.ones(60, 60, dtype=torch.bool))[2], [60])

    def test_a_model_gets_pieces_on_a_mac_only(self):
        import torch.nn.functional as F

        real = F.scaled_dot_product_attention
        for gpu, pieces in (("mps", True), ("cuda", False), ("cpu", False)):
            with mock.patch.object(attention, "device_of", return_value=gpu), attention.for_the_gpu():
                self.assertIs(F.scaled_dot_product_attention is not real, pieces, gpu)
        with mock.patch.dict(sys.modules, {"torch": None}), attention.for_the_gpu():
            pass  # a run that has not loaded torch

    def test_it_is_put_back_after_a_fault(self):
        import torch.nn.functional as F

        real = F.scaled_dot_product_attention
        with self.assertRaises(ValueError), attention.in_pieces():
            self.assertIsNot(F.scaled_dot_product_attention, real)
            raise ValueError
        self.assertIs(F.scaled_dot_product_attention, real)


if __name__ == "__main__":
    unittest.main()
