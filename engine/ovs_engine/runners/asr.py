"""Speech → caption lines with word times (transformers automatic-speech-recognition, e.g. Whisper).

Words are grouped into caption lines: a line ends at a sentence end, a pause, or when it gets long.

Speech longer than whisper's 30 s is heard in windows that overlap by 10 s. transformers joins them where both heard the
same words, but only when the second window's times are not before the first's. Whisper often times a window's first word
from the window's start, so the match is refused and the overlap comes twice, the second time going back in time.
`joined` puts that right.

Whisper has no time for a pause: the word after it starts where the one before ends. `from_their_sound` listens where that
word is really said, so that it does not light up early and a long pause ends the line."""

from __future__ import annotations

from difflib import SequenceMatcher
from pathlib import Path

from ovs_engine.runners import loading_args, ums
from ovs_engine.util import device, dtype, read_audio_16k

MAX_CHARS = 42
MAX_SECONDS = 6.0
PAUSE = 0.6
# A word this much before the one it follows starts another window. Less is mostly two windows timing words differently,
# where a word that comes again was said again ("no no no").
STEP_BACK = 1.0
# The same word heard by two windows is timed this close by both (seconds, its start's and end's difference together).
SAME_WORD = 3.0
# Loudness is heard in steps of 10 ms.
RATE, HOP = 16000, 160
# Quiet for less than this inside a word belongs to it (a "t" closes the mouth that long).
LEAST_PAUSE = 0.08
# A word starts a little before it is loud; and this much of it always stays.
LEAD, LEAST_WORD = 0.03, 0.06


def _seam(left: list[dict], right: list[dict]) -> tuple[int, int, int] | None:
    """Where two windows' words for the same seconds meet: `left` up to the first index, then `right` from the second,
    and how many different words both heard. At the word both heard whose times agree best; `None` when there is none."""

    def key(w: dict) -> str:
        return "".join(c for c in w["text"].casefold() if c.isalnum())

    a, b = [key(w) for w in left], [key(w) for w in right]
    best, same = None, set()
    for m in SequenceMatcher(None, a, b, autojunk=False).get_matching_blocks():
        for i, j in zip(range(m.a, m.a + m.size), range(m.b, m.b + m.size)):
            off = abs(left[i]["start"] - right[j]["start"]) + abs(left[i]["end"] - right[j]["end"])
            if a[i] and off <= SAME_WORD:
                same.add(a[i])
                if best is None or off < best[0]:
                    best = (off, i, j)
    return best and (best[1], best[2], len(same))


def joined(words: list[dict]) -> list[dict]:
    """The words in order, each said once: where the times go back (see above), the two readings of those seconds are
    joined at a word both have, else in the middle. No word overlaps the next."""
    out: list[dict] = []
    i = 0
    while i < len(words):
        w = words[i]
        if not out or w["start"] >= out[-1]["start"]:
            out.append(dict(w))
            i += 1
            continue
        end = out[-1]["end"]
        a = next((k for k, x in enumerate(out) if x["end"] > w["start"]), len(out) - 1)
        j = i + 1
        while j < len(words) and words[j - 1]["start"] <= words[j]["start"] <= end:
            j += 1
        left, right = out[a:], [dict(x) for x in words[i:j]]
        seam = _seam(left, right)
        small = out[-1]["start"] - w["start"] < STEP_BACK
        if seam and (not small or seam[2] > 1):
            out[a + seam[0] :] = right[seam[1] :]
        elif small:
            out.extend(right)
        else:
            middle = (w["start"] + end) / 2
            out[a:] = [x for x in left if x["start"] + x["end"] < 2 * middle] + [x for x in right if x["start"] + x["end"] >= 2 * middle]
        i = j
    for prev, w in zip(out, out[1:]):
        w["start"] = max(w["start"], prev["start"])
        w["end"] = max(w["end"], w["start"])
        prev["end"] = min(prev["end"], w["start"])
    return out


def from_their_sound(words: list[dict], audio) -> list[dict]:
    """Each word from where it is heard, not from the pause before it. Left as it is where the sound does not tell the
    two apart: a noise or music as loud as the word."""
    import numpy as np

    for w in words:
        a, b = round(w["start"] * RATE), round(w["end"] * RATE)
        x = np.asarray(audio[a:b], dtype=np.float64)
        n = len(x) // HOP
        if n * HOP < (LEAST_PAUSE + LEAST_WORD) * RATE:
            continue
        db = 10 * np.log10((x[: n * HOP].reshape(n, HOP) ** 2).mean(axis=1) + 1e-10)
        loudest, quietest = db.max(), db.min()
        # Heard: within 30 dB of its loudest, and clearly over what is there without it.
        heard = np.flatnonzero(db > max(loudest - 30, quietest + 6))
        if loudest < -60 or loudest - quietest < 20 or not len(heard) or heard[0] * HOP < LEAST_PAUSE * RATE:
            continue
        w["start"] = min(w["start"] + float(heard[0]) * HOP / RATE - LEAD, w["end"] - LEAST_WORD)
    return words


def lines(words: list[dict]) -> list[dict]:
    out: list[dict] = []
    cur: list[dict] = []

    def flush() -> None:
        if cur:
            text = "".join(w["text"] for w in cur).strip()
            if text:
                out.append({"start": cur[0]["start"], "end": cur[-1]["end"], "text": text, "words": list(cur)})
        cur.clear()

    for w in words:
        if cur:
            gap = w["start"] - cur[-1]["end"]
            length = len("".join(x["text"] for x in cur) + w["text"])
            if gap > PAUSE or length > MAX_CHARS or w["end"] - cur[0]["start"] > MAX_SECONDS:
                flush()
        cur.append(w)
        if w["text"].strip().endswith((".", "?", "!", "。", "？", "！")):
            flush()
    flush()
    return out


def _load(model: dict):
    from transformers import pipeline

    return pipeline("automatic-speech-recognition", model=model["repo"], dtype=dtype(), device=device(), ignore_warning=True, **loading_args(model))


def _at_once() -> int:
    """How many windows are heard at once. With the times of its words each takes 3.6 GB beside the model
    (whisper-large-v3-turbo); two are a quarter faster than one, more are hardly faster than two."""
    import torch

    return 2 if torch.cuda.is_available() and torch.cuda.mem_get_info()[0] > 10e9 else 1


def transcribe(asr, audio, language: str = "auto", prompt: str = "") -> list[dict]:
    """The words of the sound. `prompt`: what the model is told was said just before."""
    kw = {"task": "transcribe"}
    if language and language != "auto":
        kw["language"] = language
    if prompt:
        kw["prompt_ids"] = asr.tokenizer.get_prompt_ids(prompt, return_tensors="pt").to(asr.model.device)
    r = asr({"raw": audio, "sampling_rate": 16000}, return_timestamps="word", chunk_length_s=30, batch_size=_at_once(), generate_kwargs=kw)
    words = []
    for c in r.get("chunks", []):
        a, b = c.get("timestamp") or (None, None)
        if a is None:
            continue
        words.append({"start": float(a), "end": float(a + 0.3 if b is None else b), "text": c["text"]})
    words = joined(words)
    return words if audio is None else from_their_sound(words, audio)


def generate(model: dict, inputs: dict, out: Path, report) -> dict:  # noqa: ARG001 - writes no files
    report.message("Reading the audio…")
    audio = read_audio_16k(inputs["audio"]["path"])
    if audio.size == 0:
        raise RuntimeError("That clip has no sound to caption.")
    report.progress(0.1)
    report.message("Loading the model…")
    asr = _load(model)
    report.progress(0.25)
    report.message(f"Listening to {audio.size / 16000:.0f} s of audio…")
    language, lists = inputs.get("language", "auto"), inputs.get("ums")
    words = transcribe(asr, audio, language)
    if lists:
        report.progress(0.5)
        report.message("Listening for ums…")
        words = ums.add(asr, words, audio, language, lists, lambda part: report.progress(0.5 + part / 2))
    report.progress(1.0)
    return {"kind": "captions", "segments": lines(words)}


def smoke(model: dict, out: Path, report) -> dict:
    import numpy as np

    t = np.arange(16000, dtype=np.float32) / 16000
    transcribe(_load(model), (0.1 * np.sin(2 * np.pi * 440 * t)).astype(np.float32))
    return {"ok": True}
