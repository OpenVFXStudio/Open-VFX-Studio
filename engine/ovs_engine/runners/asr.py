"""Speech → caption lines with word times (transformers automatic-speech-recognition, e.g. Whisper).

Words are grouped into caption lines: a line ends at a sentence end, a pause, or when it gets long.

Speech longer than whisper's 30 s is heard in windows that overlap by 10 s. transformers joins them where both heard the
same words, but only when the second window's times are not before the first's. Whisper often times a window's first word
from the window's start, so the match is refused and the overlap comes twice, the second time going back in time.
`joined` puts that right."""

from __future__ import annotations

from difflib import SequenceMatcher
from pathlib import Path

from ovs_engine.runners import loading_args
from ovs_engine.util import device, dtype, read_audio_16k

MAX_CHARS = 42
MAX_SECONDS = 6.0
PAUSE = 0.6
# A word this much before the one it follows starts another window. Less is mostly two windows timing words differently,
# where a word that comes again was said again ("no no no").
STEP_BACK = 1.0
# The same word heard by two windows is timed this close by both (seconds, its start's and end's difference together).
SAME_WORD = 3.0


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


def transcribe(asr, audio, language: str = "auto") -> list[dict]:
    kw = {"task": "transcribe"}
    if language and language != "auto":
        kw["language"] = language
    r = asr({"raw": audio, "sampling_rate": 16000}, return_timestamps="word", chunk_length_s=30, batch_size=8, generate_kwargs=kw)
    words = []
    for c in r.get("chunks", []):
        a, b = c.get("timestamp") or (None, None)
        if a is None:
            continue
        words.append({"start": float(a), "end": float(a + 0.3 if b is None else b), "text": c["text"]})
    return joined(words)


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
    words = transcribe(asr, audio, inputs.get("language", "auto"))
    report.progress(1.0)
    return {"kind": "captions", "segments": lines(words)}


def smoke(model: dict, out: Path, report) -> dict:
    import numpy as np

    t = np.arange(16000, dtype=np.float32) / 16000
    transcribe(_load(model), (0.1 * np.sin(2 * np.pi * 440 * t)).astype(np.float32))
    return {"ok": True}
