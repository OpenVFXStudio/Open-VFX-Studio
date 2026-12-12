"""Speech → caption lines with word times (transformers automatic-speech-recognition, e.g. Whisper).

Words are grouped into caption lines: a line ends at a sentence end, a pause, or when it gets long."""

from __future__ import annotations

from pathlib import Path

from ovs_engine.runners import loading_args
from ovs_engine.util import device, read_audio_16k

MAX_CHARS = 42
MAX_SECONDS = 6.0
PAUSE = 0.6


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
    import torch
    from transformers import pipeline

    return pipeline("automatic-speech-recognition", model=model["repo"], dtype=torch.float16, device=device(), ignore_warning=True, **loading_args(model))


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
    return words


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
