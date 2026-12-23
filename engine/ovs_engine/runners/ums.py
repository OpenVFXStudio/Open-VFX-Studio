"""The ums of speech (`um`, `음`). Whisper is made to leave them out; after a prompt that has some in it, it writes them.

Such a prompt has its price: now and then the model goes on writing the prompt's words, or one of them again and again, and
it writes the rest a little otherwise. So the words stay those it hears without one (`asr.py`), and of what it hears with
the prompt, piece by piece, `put_in` takes the ums that have a sound of their own, and the words where the first hearing
has a hole."""

from __future__ import annotations

from itertools import groupby

RATE, HOP = 16000, 160
STEP = HOP / RATE
# A piece the model hears at once (it takes 30 s), and how long before its end the quietest place is looked for (seconds).
PIECE, SEEK = 28.0, 10.0
# Quiet shorter than this is inside a word (seconds).
CLOSED = 0.06
# How far off the model may time an um, the shortest sound that is one, and the longest it is taken to be (seconds).
OFF, LEAST, MOST = 0.15, 0.08, 1.6
# The same um more often in a row is the model going round in a circle.
IN_A_ROW = 3
# Speech this long without a word: the first hearing missed it (seconds).
HOLE = 2.5


def plain(text: str) -> str:
    """A word as it is compared: its letters in small ones, a drawn-out one once (`fillers.rs` does the same)."""
    out = ""
    for c in text.lower():
        if c.isalnum() and not out.endswith(c):
            out += c
    return out


def loudness(audio):
    """In dB, for each step of 10 ms."""
    import numpy as np

    n = len(audio) // HOP
    x = np.asarray(audio[: n * HOP], dtype=np.float64).reshape(n, HOP)
    return 10 * np.log10((x**2).mean(axis=1) + 1e-10)


def sounds(audio) -> list[tuple[float, float]]:
    """From when to when there is a sound (seconds): within 30 dB of the loud words, and over what is always there."""
    import numpy as np

    db = loudness(audio)
    if not len(db) or (loud := float(np.percentile(db, 95))) < -60:
        return []
    out: list[list[int]] = []
    for i in np.flatnonzero(db > max(loud - 30, float(np.percentile(db, 5)) + 6)).tolist():
        if out and i - out[-1][1] < round(CLOSED / STEP):
            out[-1][1] = i + 1
        else:
            out.append([i, i + 1])
    return [(a * STEP, b * STEP) for a, b in out]


def pieces(audio) -> list[tuple[int, int]]:
    """The sound in parts the model hears at once (samples), each cut where it is quietest."""
    import numpy as np

    db, out, at = loudness(audio), [], 0
    # A fifth of a second round each step.
    calm = np.convolve(db, np.ones(20) / 20, "same") if len(db) >= 20 else db
    while len(audio) - at > PIECE * RATE:
        a, b = round((at / RATE + PIECE - SEEK) / STEP), round((at / RATE + PIECE) / STEP)
        cut = (a + int(calm[a:b].argmin())) * HOP
        out.append((at, cut))
        at = cut
    return [*out, (at, len(audio))]


def _overlap(a: float, b: float, c: float, d: float) -> float:
    return max(0.0, min(b, d) - max(a, c))


def its_sound(w: dict, loud: list[tuple[float, float]]) -> tuple[float, float] | None:
    """The sound that is the um `w`: in its time as the model gives it there is often the end of the word before too, and
    the quiet round it, so it is the longest one there."""
    a, b = w["start"] - OFF, w["end"] + OFF
    sound = max(loud, key=lambda s: _overlap(w["start"], w["end"], *s), default=None)
    if sound is None or _overlap(w["start"], w["end"], *sound) < LEAST / 2:
        return None
    start, end = max(sound[0], a), min(sound[1], b)
    return (start, end) if LEAST <= end - start <= MOST else None


def heard_ums(heard: list[dict], loud: list[tuple[float, float]], names: set[str]) -> list[tuple[dict, dict]]:
    """The ums among the words heard with the prompt, each as long as its sound, and as the model gave it."""
    out: list[tuple[dict, dict]] = []
    for word, same in groupby(heard, key=lambda w: plain(w["text"])):
        run = list(same)
        if word not in names or len(run) > IN_A_ROW:
            continue
        for w in run:
            at = its_sound(w, loud)
            if at and not (out and at[0] < out[-1][0]["end"]):
                out.append(({"start": at[0], "end": at[1], "text": w["text"]}, w))
    return out


def put_in(words: list[dict], heard: list[dict], audio, list_: list[str]) -> list[dict]:
    """`words` with the ums of `heard` in them, and its words where `words` has a hole. In order; none overlaps the next."""
    loud = sounds(audio)

    def talk(a: float, b: float) -> float:
        return sum(_overlap(a, b, *s) for s in loud)

    edges = [0.0, *(x for w in words for x in (w["start"], w["end"])), len(audio) / RATE]
    holes = [(a, b) for a, b in zip(edges[::2], edges[1::2]) if talk(a, b) >= HOLE]
    names = {plain(w) for w in list_} - {""}
    # Over silence the model writes words nobody said.
    said = [w for w in heard if plain(w["text"]) not in names and talk(w["start"], w["end"]) >= LEAST / 2]
    lost = [w for w in said if any(a <= w["start"] and w["end"] <= b for a, b in holes)]
    out = [dict(w) for w in words]
    found = heard_ums(heard, loud, names)
    # Written by both: once, where the second hearing has it.
    twice = lambda w: any(_overlap(g["start"], g["end"], w["start"], w["end"]) for _, g in found)  # noqa: E731
    out = [w for w in out if plain(w["text"]) not in names or not twice(w)]
    for w in out:
        if plain(w["text"]) in names and (at := its_sound(w, loud)):
            w["start"], w["end"] = max(w["start"], at[0]), min(w["end"], at[1])
    for u, _ in found:
        a, b = u["start"], u["end"]
        over = [w for w in out if _overlap(a, b, w["start"], w["end"]) > 0]
        # A word that is nothing but this sound: the first hearing took it for a word, and may be right.
        if any(talk(w["start"], w["end"]) and talk(w["start"], a) + talk(b, w["end"]) < LEAST / 2 for w in over):
            continue
        for w in over:
            if talk(w["start"], a) > talk(b, w["end"]):
                w["end"] = max(w["start"], a)
            else:
                w["start"] = min(w["end"], b)
        out.append(dict(u))
    out += [dict(w) for w in lost]
    out.sort(key=lambda w: (w["start"], w["end"]))
    for prev, w in zip(out, out[1:]):
        prev["end"] = min(prev["end"], w["start"])
    return out


def language_of(asr, audio, parts: list[tuple[int, int]]) -> str:
    """The language the model hears where most is said."""
    a, b = max(parts, key=lambda p: sum(e - s for s, e in sounds(audio[p[0] : p[1]])))
    x = asr.feature_extractor(audio[a:b], sampling_rate=RATE, return_tensors="pt").input_features
    token = asr.model.detect_language(x.to(asr.model.device, asr.model.dtype))
    return asr.tokenizer.decode(token.flatten()[:1]).strip("<|>")


def add(asr, words: list[dict], audio, language: str, lists: dict[str, dict], progress=lambda _part: None) -> list[dict]:
    """`words` with the ums in them. `lists`: for each language the words that are ums, and a prompt with some in it."""
    from ovs_engine.runners.asr import transcribe

    parts = pieces(audio)
    if not language or language == "auto":
        language = language_of(asr, audio, parts)
    said = lists.get(language)
    if not said:
        return words
    heard: list[dict] = []
    for i, (a, b) in enumerate(parts):
        if sounds(audio[a:b]):
            got = transcribe(asr, audio[a:b], language, said["prompt"])
            heard += [{**w, "start": w["start"] + a / RATE, "end": w["end"] + a / RATE} for w in got]
        progress((i + 1) / len(parts))
    return put_in(words, heard, audio, said["words"])
