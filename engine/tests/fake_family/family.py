"""A fake model family for the engine's tests: the family.py contract without torch.

Inputs: `fail` raises RuntimeError("boom"); `hold` (with `release`, a file path) reports once and then holds until the
run is cancelled or the release file appears, so tests about a working run do not depend on timing.

`use` (a part name) calls `report.use(part)` and reports the part it got back. `places` reports `report.place(part)`
for each part. `route` readies each part as a real family does: offloaded when placed "offload", else `use`d, and a
"ramThenGpu" part parked again after its use. `drop` (a part name) uses that part, then `report.drop`s it. `encode_then_park` uses and parks the text encoder only. `import` (a module name) imports it during the run, as a real family
imports torch.

`make` (a colour name) draws an 8 × 8 picture of that colour as `image.png` and answers it as `{"kind": "image",
"files": ["image.png"]}`, with the `inputs` it got (pipelines' kit tests). `decode(pipe, latents, report)` answers
`{"decoded": latents}`.

`load_part` holds while `<path>.hold` exists (it first writes `<path>.loading`), until `<path>.release` appears (a
warm that is loading a part, for the cancel tests).

`load_part` counts loads per part and `build` counts builds (module-level, read back through `run`'s result), so a
test can see the engine reuse loaded parts.
"""

from __future__ import annotations

import importlib
import time
from pathlib import Path

CLASSES: dict[str, str] = {
    "text_encoder": "fake:TextEncoder",
    "transformer": "fake:Transformer",
    "vae": "fake:Decoder",
}

LOADS: dict[str, int] = {}
BUILDS = 0
ENCODED = 0  # how often `cache` ran its builder (the prompt cache tests)


class FakePart:
    def __init__(self, part: str, variant: str, path: str | None) -> None:
        self.part = part
        self.variant = variant
        self.path = path


def load_part(part: str, variant: dict, path: str | None) -> FakePart:
    if path and Path(path + ".hold").exists():
        Path(path + ".loading").write_text("")
        end = time.monotonic() + 10
        while not Path(path + ".release").exists() and time.monotonic() < end:
            time.sleep(0.01)
    LOADS[part] = LOADS.get(part, 0) + 1
    return FakePart(part, variant["id"], path)


def build(parts: dict, files: dict) -> object:
    global BUILDS
    BUILDS += 1
    return {"parts": dict(parts), "files": dict(files)}


def run(pipe, inputs: dict, out: Path, report) -> dict:
    report.message("Fake run starting")
    if inputs.get("import"):
        importlib.import_module(inputs["import"])
    if inputs.get("fail"):
        raise RuntimeError("boom")
    if inputs.get("hold"):
        # Reports once, then holds until cancelled (check() raises Cancelled) or the test creates the release file.
        report.progress(0.5)
        release = Path(inputs["release"]) if inputs.get("release") else None
        while release is None or not release.exists():
            report.check()
            time.sleep(0.01)
        report.progress(1.0)
    else:
        for i in range(5):
            time.sleep(0.05)
            report.progress((i + 1) / 5)
    encoded = None
    if inputs.get("cache") is not None:  # a family that caches its encoded prompt
        def encode() -> str:
            global ENCODED
            ENCODED += 1
            return f"cond:{inputs['cache']}"

        encoded = report.cached("prompt", (inputs["cache"],), encode)
    if inputs.get("phases"):  # a family that reports where its time goes
        report.phase("prompt")
        report.phase("steps")
        for _ in range(3):
            report.step()
        report.phase("decode")
    used = report.use(inputs["use"]).part if inputs.get("use") else None
    if inputs.get("park_others_first"):  # MiniMax H3's old prompt hook: parks the other parts, then the encoder
        report.park("transformer")
        report.use("text_encoder")
    if inputs.get("encode_then_park"):  # an older family: it never uses its "gpu" parts, only parks the encoder
        report.use("text_encoder")
        report.park("text_encoder")
    if inputs.get("drop"):
        report.use(inputs["drop"])
        report.drop(inputs["drop"])
        report.park(inputs["drop"])  # a family's later "park every other part" may name it again: nothing happens
    if inputs.get("route"):
        for part in pipe["parts"]:
            if report.place(part) == "offload":
                report.offload(part)
            else:
                report.use(part)
                if report.place(part) == "ramThenGpu":
                    report.park(part)
    places = {part: report.place(part) for part in pipe["parts"]} if inputs.get("places") else None
    made: dict = {}
    if inputs.get("make"):
        from PIL import Image

        Image.new("RGB", (8, 8), str(inputs["make"])).save(out / "image.png")
        made = {"kind": "image", "files": ["image.png"], "inputs": inputs}
    return {
        **made,
        "used": used,
        "places": places,
        "shared": pipe["files"].get("shared"),
        "loads": dict(LOADS),
        "builds": BUILDS,
        "encoded": encoded,
        "encodes": ENCODED,
        "controlnets": {k: type(v).__name__ for k, v in getattr(report, "controlnets", {}).items()},
        "parts": {name: p.variant for name, p in pipe["parts"].items()},
        "out": str(out),
    }


def decode(pipe, latents, report) -> dict:
    report.check()
    return {"decoded": latents}
