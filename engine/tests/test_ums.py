"""The ums: put in among the words the model hears without a prompt, and nothing else of what a prompt makes it write."""

import unittest

import numpy as np

from ovs_engine.runners import ums

LIST = ["um", "uh", "hmm"]


def words(*rows: tuple[str, float, float]) -> list[dict]:
    return [{"text": t, "start": a, "end": b} for t, a, b in rows]


def sound(length: float, *parts: tuple[float, float]) -> np.ndarray:
    """A voice in `parts` (seconds), the hiss of a room between."""
    t = np.arange(round(length * 16000)) / 16000
    on = sum(((t >= a) & (t < b)).astype(float) for a, b in parts) if parts else 0 * t
    return (0.2 * on * np.sin(2 * np.pi * 180 * t) + 0.0005 * np.sin(2 * np.pi * 3000 * t)).astype(np.float32)


# "I" 0.2-0.6, an um 1.0-1.3, "go" 1.6-2.0; the first hearing gives the um's time to "go".
AUDIO = sound(3, (0.2, 0.6), (1.0, 1.3), (1.6, 2.0))
SAID = words((" I", 0.2, 0.6), (" go", 0.97, 2.0))


class Ums(unittest.TestCase):
    def texts(self, got: list[dict]) -> str:
        for a, b in zip(got, got[1:]):
            self.assertLessEqual(a["end"], b["start"], (a, b))
        return "".join(w["text"] for w in got)

    def test_an_um_goes_in_with_its_own_sound_and_the_word_after_it_starts_later(self):
        # The model gives it the quiet after it too.
        heard = words((" I", 0.2, 0.6), (" um,", 0.98, 1.6), (" goes", 1.6, 2.0))
        got = ums.put_in(SAID, heard, AUDIO, LIST)
        self.assertEqual(self.texts(got), " I um, go")
        self.assertAlmostEqual(got[1]["start"], 1.0, delta=0.02)
        self.assertAlmostEqual(got[1]["end"], 1.3, delta=0.02)
        self.assertGreaterEqual(got[2]["start"], got[1]["end"])
        self.assertEqual(got[2]["end"], 2.0)
        self.assertEqual(SAID[1]["start"], 0.97, "what was given stays as it was")

    def test_an_um_nobody_said_stays_out(self):
        # In the quiet, and one that comes again and again.
        for heard in (words((" um", 2.4, 2.8)), words(*[(" um", 1.0, 1.05 + i / 100) for i in range(4)])):
            self.assertEqual(ums.put_in(SAID, heard, AUDIO, LIST), SAID)

    def test_a_word_the_first_hearing_wrote_is_no_um(self):
        said = words((" I", 0.2, 0.6), (" am", 1.0, 1.3), (" go", 1.6, 2.0))
        self.assertEqual(ums.put_in(said, words((" um", 1.0, 1.3)), AUDIO, LIST), said)

    def test_an_um_both_wrote_is_there_once_and_as_long_as_its_sound(self):
        said = words((" I", 0.2, 0.6), (" Um,", 1.0, 1.5), (" go", 1.6, 2.0))
        got = ums.put_in(said, words((" um", 1.0, 1.4)), AUDIO, LIST)
        self.assertEqual(self.texts(got), " I um go")
        self.assertAlmostEqual(got[1]["end"], 1.3, delta=0.02)
        # The first hearing has it a little early, over the end of "I" alone.
        said = words((" I", 0.2, 0.4), (" um", 0.4, 1.05), (" go", 1.05, 2.0))
        got = ums.put_in(said, words((" um", 0.7, 1.5)), AUDIO, LIST)
        self.assertEqual(self.texts(got), " I um go")
        self.assertAlmostEqual(got[1]["start"], 1.0, delta=0.02)

    def test_the_end_of_the_word_before_is_not_the_um(self):
        # The model has it from 0.4 on, where "I" is still said.
        for said, heard in ((SAID, words((" um", 0.4, 1.5))), (words((" I", 0.2, 0.4), (" um", 0.4, 1.5), (" go", 1.6, 2.0)), [])):
            um = next(w for w in ums.put_in(said, heard, AUDIO, LIST) if w["text"] == " um")
            self.assertAlmostEqual(um["start"], 1.0, delta=0.02)

    def test_speech_the_first_hearing_left_out_comes_from_the_second(self):
        audio = sound(8, (0.2, 0.6), (1.0, 5.0), (6.0, 6.4))
        said = words((" I", 0.2, 0.6), (" end", 6.0, 6.4))
        heard = words((" Eye", 0.2, 0.6), (" went", 1.0, 3.0), (" home", 3.0, 5.0), (" and", 6.0, 6.4))
        self.assertEqual(self.texts(ums.put_in(said, heard, audio, LIST)), " I went home end")

    def test_pieces_are_cut_where_it_is_quiet_and_none_is_too_long(self):
        audio = sound(70, (0, 20), (20.5, 41), (41.6, 70))
        got = ums.pieces(audio)
        self.assertEqual([got[0][0], got[-1][1]], [0, len(audio)])
        self.assertEqual([b for _, b in got[:-1]], [a for a, _ in got[1:]])
        self.assertTrue(all(b - a <= 28 * 16000 for a, b in got))
        self.assertTrue(20 <= got[0][1] / 16000 <= 20.5, got)
        self.assertEqual(ums.pieces(sound(5, (0, 5))), [(0, 5 * 16000)])

    def test_only_a_language_with_a_list_is_heard_again(self):
        self.assertIs(ums.add(None, SAID, AUDIO, "xx", {"en": {"words": LIST, "prompt": "Um..."}}), SAID)

    def test_each_piece_is_heard_with_the_prompt(self):
        asked = []

        class Asr:
            class tokenizer:  # noqa: N801 - as transformers names it
                @staticmethod
                def get_prompt_ids(text, return_tensors):  # noqa: ARG004
                    asked.append(text)
                    return Ids()

            def __call__(self, _audio, generate_kwargs, **_k):
                asked.append(generate_kwargs["language"])
                return {"chunks": [{"text": " um", "timestamp": (1.0, 1.3)}]}

        class Ids:
            def to(self, _device):
                return self

            device = "cpu"

        Asr.model = Ids()
        got = ums.add(Asr(), SAID, AUDIO, "en", {"en": {"words": LIST, "prompt": "Um... so"}})
        self.assertEqual(asked, ["Um... so", "en"])
        self.assertEqual(self.texts(got), " I um go")


if __name__ == "__main__":
    unittest.main()
