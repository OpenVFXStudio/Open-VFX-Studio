"""A model at work leaves the graphics card to the screen: the windows drawn meanwhile (OVS's preview) do not stand still."""

import os
import subprocess
import sys
import unittest

LOOK = """
import ctypes, sys
from ctypes import wintypes
from ovs_engine import __main__ as engine
engine.main(["ovs_engine"])
now = ctypes.c_int(-1)
me = ctypes.windll.kernel32.GetCurrentProcess
me.restype = wintypes.HANDLE
ctypes.windll.gdi32.D3DKMTGetProcessSchedulingPriorityClass(wintypes.HANDLE(me()), ctypes.byref(now))
print("class", now.value)
"""


@unittest.skipUnless(os.name == "nt", "how Windows shares the card out")
class ScreenFirstTest(unittest.TestCase):
    def test_the_engine_is_below_the_screen_in_the_cards_queue(self):
        said = subprocess.run([sys.executable, "-c", LOOK], capture_output=True, text=True, check=False)
        # 0 idle, 1 below normal, 2 normal (every program's own).
        self.assertIn("class 1", said.stdout, said.stderr)
