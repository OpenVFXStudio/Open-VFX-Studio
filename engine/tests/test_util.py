"""The device and number format adapters run with: CUDA, then MPS, else the CPU (a PC with no GPU OVS can use runs the
light models there), and the format each backend computes in."""

import unittest
from unittest import mock

import torch

from ovs_engine import util


def _backend(cuda: bool, mps: bool, bf16: bool = True):
    return (
        mock.patch.object(torch.cuda, "is_available", return_value=cuda),
        mock.patch.object(torch.cuda, "is_bf16_supported", return_value=bf16),
        mock.patch.object(torch.backends.mps, "is_available", return_value=mps),
    )


class DeviceTest(unittest.TestCase):
    def check(self, cuda: bool, mps: bool, want_device: str, want_dtype, bf16: bool = True):
        a, b, c = _backend(cuda, mps, bf16)
        with a, b, c:
            self.assertEqual(util.device(), want_device)
            self.assertEqual(util.dtype(), want_dtype)

    def test_cuda_computes_in_bfloat16_where_the_card_can(self):
        self.check(True, False, "cuda", torch.bfloat16)
        self.check(True, False, "cuda", torch.float16, bf16=False)

    def test_mps_computes_in_float16(self):
        self.check(False, True, "mps", torch.float16)

    def test_no_gpu_runs_on_the_cpu_in_float32(self):
        self.check(False, False, "cpu", torch.float32)


class BuildSettingsTest(unittest.TestCase):
    def test_a_build_hands_its_settings_to_the_adapter(self):
        with mock.patch.dict("os.environ", {"OVS_BUILD_SETTINGS": '{"tile": 256}'}):
            self.assertEqual(util.build_settings(), {"tile": 256})
        with mock.patch.dict("os.environ", {"OVS_BUILD_SETTINGS": "null"}):
            self.assertEqual(util.build_settings(), {})


if __name__ == "__main__":
    unittest.main()
