"""Captions from speech longer than one 30 s window: the word times whisper's pipeline returns, joined in order."""

import unittest

import numpy as np

from ovs_engine.runners import asr


def words(*rows: tuple[str, float, float]) -> list[dict]:
    return [{"text": t, "start": a, "end": b} for t, a, b in rows]


def pipeline(rows: list[dict]):
    """A stand-in for the transformers pipeline: answers with `rows` as its chunks."""
    return lambda *_a, **_k: {"chunks": [{"text": w["text"], "timestamp": (w["start"], w["end"])} for w in rows]}


def sound(*parts: tuple[float, float]) -> np.ndarray:
    """Two seconds and a half at 16 kHz: a voice in `parts` (seconds), the hiss of a room between."""
    t = np.arange(40000) / 16000
    on = sum(((t >= a) & (t < b)).astype(float) for a, b in parts)
    return (0.2 * on * np.sin(2 * np.pi * 180 * t) + 0.0005 * np.sin(2 * np.pi * 3000 * t)).astype(np.float32)


# As whisper-large-v3-turbo returned two windows (0-30 s and 20-50 s) for real speech (other words, the same times): the
# second window's first word is timed from the window's start, transformers takes the overlap for new speech, and it
# comes twice.
TWICE = words(
    (" Look,", 18.76, 19.08), (" there.", 19.26, 19.7),
    (" I", 25.44, 25.62), (" see", 25.62, 25.84), (" boats", 25.84, 26.32), (" Boat", 27.24, 29.92), (" sink.", 29.92, 29.98),
    (" I", 20.0, 23.92), (" see", 23.92, 25.84), (" boats.", 25.84, 26.7), (" Boat", 29.64, 29.94), (" sinks.", 29.94, 30.44),
    (" Why?", 30.44, 31.0),
)  # fmt: skip


class JoinedWindows(unittest.TestCase):
    def check_order(self, got: list[dict]) -> None:
        for a, b in zip(got, got[1:]):
            self.assertLessEqual(a["start"], a["end"])
            self.assertLessEqual(a["end"], b["start"], (a, b))

    def test_an_overlap_returned_twice_is_said_once(self):
        got = asr.transcribe(pipeline(TWICE), None)
        self.assertEqual("".join(w["text"] for w in got), " Look, there. I see boats. Boat sinks. Why?")
        self.check_order(got)
        # Every line is where it is said, not from the start of the window.
        self.assertEqual([(x["text"], x["start"]) for x in asr.lines(got)][1:], [("I see boats.", 25.44), ("Boat sinks.", 29.64), ("Why?", 30.44)])

    def test_windows_that_agree_on_no_word_are_cut_in_the_middle_of_the_overlap(self):
        rows = words((" one", 1, 2), (" aa", 21, 22), (" bb", 28, 29.8), (" cc", 20, 22), (" dd", 28, 29), (" two", 31, 32))
        got = asr.transcribe(pipeline(rows), None)
        self.assertEqual("".join(w["text"] for w in got), " one aa dd two")
        self.check_order(got)

    def test_a_small_step_back_loses_no_word(self):
        rows = words((" big", 24.5, 24.9), (" red", 24.9, 25.2), (" dog", 24.8, 25.3), (" runs", 25.28, 25.6))
        got = asr.transcribe(pipeline(rows), None)
        self.assertEqual("".join(w["text"] for w in got), " big red dog runs")
        self.check_order(got)

    def test_a_word_said_twice_at_a_small_step_back_is_kept(self):
        rows = words((" no", 5.0, 5.3), (" no", 5.3, 5.6), (" no", 5.28, 5.9), (" stop", 6.0, 6.4))
        got = asr.transcribe(pipeline(rows), None)
        self.assertEqual("".join(w["text"] for w in got), " no no no stop")
        self.check_order(got)

    def test_a_short_overlap_returned_twice_is_said_once(self):
        rows = words((" boats", 20.1, 20.6), (" I", 29.0, 29.2), (" see", 29.3, 29.8), (" I", 28.95, 29.2), (" see", 29.3, 29.7), (" them", 29.8, 30.4))
        got = asr.transcribe(pipeline(rows), None)
        self.assertEqual("".join(w["text"] for w in got), " boats I see them")
        self.check_order(got)

    def test_words_in_order_are_left_as_they_are(self):
        rows = words((" big", 0.5, 0.9), (" big", 0.9, 1.2), (" dog.", 1.4, 1.8))
        self.assertEqual(asr.transcribe(pipeline(rows), None), [{"start": w["start"], "end": w["end"], "text": w["text"]} for w in rows])

    def test_a_word_after_a_pause_starts_when_it_is_said(self):
        # Whisper gives the pause to the word after it.
        rows = words((" six", 0.2, 0.6), (" fifteen", 0.6, 1.5), (" now", 1.5, 1.9))
        got = asr.transcribe(pipeline(rows), sound((0.2, 0.6), (1.0, 1.9)))
        self.assertEqual([w["text"] for w in got], [" six", " fifteen", " now"])
        self.assertAlmostEqual(got[1]["start"], 0.97, delta=0.02)
        self.assertEqual((got[0]["end"], got[1]["end"], got[2]["start"]), (0.6, 1.5, 1.5))

    def test_a_long_pause_ends_the_line_before_it(self):
        rows = words((" one", 0.2, 0.6), (" two", 0.6, 2.4))
        got = asr.transcribe(pipeline(rows), sound((0.2, 0.6), (2.0, 2.4)))
        self.assertEqual([x["text"] for x in asr.lines(got)], ["one", "two"])

    def test_a_word_keeps_its_start_where_no_pause_can_be_heard(self):
        rows = words((" one", 0.2, 0.6), (" two", 0.6, 1.5))
        said = [w["start"] for w in rows]
        # Music over the pause; a pause as short as between two sounds of one word; nothing there at all.
        music = sound((0.2, 0.6), (1.0, 1.5)) + sound((0.0, 2.0)) * 0.3
        for audio in (music, sound((0.2, 0.6), (0.65, 1.5)), sound((0.2, 0.6))):
            self.assertEqual([w["start"] for w in asr.transcribe(pipeline(rows), audio)], said)


if __name__ == "__main__":
    unittest.main()
