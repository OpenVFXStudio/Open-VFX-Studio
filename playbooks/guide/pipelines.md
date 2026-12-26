<!-- ovs-guide: {"title":"Pipelines and techniques","about":"Several models chained in one run with Python code (run_pipeline and the kit: kit.run, add-ons, saving), three worked examples, and keeping what worked as a technique the user runs again (save_technique, list_techniques, run_technique, update_technique, rename_technique)."} -->
# Pipelines and techniques

A pipeline is a short Python function that runs several models in one job, in OVS's model engine on this PC: a photo
→ its depth → a new picture that follows it; a picture → refined; pictures → a video. A technique is a pipeline kept
with a form, so the user (or you) can run it again in any project.

**Try the simple way first.** Pick a model and run `generate` (with add-ons), or use a look (`list_looks`): that covers
most asks. Write a pipeline only for what they do not cover: several models in a row, a step between them, many frames
made into one video. Look at the result large (`get_frame`, or the asset itself): faces, hands and writing, and in a video
its first, middle and last frames. Mend what is wrong before you show it, then save what worked with `save_technique`.

## Running one

`run_pipeline({code, name?, models, addons?, inputs?})`:
- `code` defines `def pipeline(kit, inputs):` and is at most 64 KiB.
- `models` lists every model the code runs, by id (`list_models`; each installed). `addons` lists every add-on it uses
  (`list_addons`; installed, each made for one of the models). The kit refuses anything else: a model or add-on the code
  did not declare is an error when it is called.
- `inputs` is what the code reads. A picture or video of the project is `{"asset": "<id>"}` (anywhere in `inputs`):
  the code gets its file path. For the pictures of a video: `from ovs_engine import frames`, then `files, fps =
  frames.decode(path, kit.out / "in")` (PNG files, in step with its sound). `inputs["seed"]` is always set (OVS picks
  one when you give none): pass it to each model, so Make again gives the same result.
- It answers a job, as `generate` does: wait with `get_job({id, waitSec: 60})`. Its result names the new assets, one
  per file the code saved, added in one undoable step. Each has a recipe card with the code (`get_recipe`), and
  `make_again` works on it.
- `get_status` guesses the time of a waiting run from earlier runs of the same code with inputs of the same shape. New
  code has no estimate (`noEstimate`) until it has run once, so put what changes from run to run (prompts, sizes, seeds)
  in `inputs`, not in the code. Tell the user there is no estimate rather than guess one.
- No one approves it. It runs at once, offline (no model files download), inside OVS's engine on the user's PC: it
  is not sandboxed. Its code is on every result's card for anyone to read. Write only what the task needs: no network, no
  files outside the kit, no installs.

When it fails, the job's `error` names the line: `pipeline.py line 12: ...`. Fix that and run it again. `print(...)`
goes to the engine's log, not to you. Do not call `exit()` (it is an error): return from `pipeline` instead. Stop
ends a run at the next kit call or the next turn of a loop.

## The kit

| Call | What it does |
| --- | --- |
| `kit.run(model, inputs, addons=None)` | Runs a declared model with its inputs (as `inspect_model({model})` lists them) and returns a `Result`. A picture, a path or a `Result` in `inputs` goes in as its file. |
| `Result` | `.kind`, `.files` (paths), `.image(i=0)` (the i-th file as a picture), `.audio(i=0)` (its sound: samples and rate), `.data` (the model's own answer), `.fps` (a video answered as frames) |
| `kit.lora(id, strength=1.0)` | An entry for `addons=`. |
| `kit.controlnet(id, image, strength=1.0, start=0.0, end=1.0, mode=None)` | An entry for `addons=`. `image` is the control map (a picture, a path or a `Result`); `mode` is for a union ControlNet, one of its `modes`. |
| `kit.ip_adapter(id, image, strength=0.6)` | An entry for `addons=`; `image` is the reference picture. |
| `kit.save_image(img, name=None)` | Saves a picture as an output (PNG; `.jpg` or `.webp` when the name says so). Returns its path. |
| `kit.save_video(frames, fps, name=None)` | Saves frames (pictures, all one size) as an MP4 output, through OVS's ffmpeg. `fps` 1 to 240. |
| `kit.save_audio(samples, rate, name=None)` | Saves samples (floats -1 to 1, or int16) as a 16-bit WAV output. |
| `kit.open_audio(path)` | `(samples, rate)` of any sound file, a video's sound or a `Result`: float32, `(n, channels)`, as `save_audio` takes them. `result.audio(i=0)` does it for a result's file (a voice, music). |
| `kit.open(path)` | A picture from a file, turned the way its EXIF says. |
| `kit.fit(img, w, h, fill=(0, 0, 0))`, `kit.canny(img)`, `kit.softedge(img)`, `kit.normal_from_depth(depth)` | The control-map helpers `make_control_map` uses. |
| `kit.report` | `progress(f)` (0 to 1), `message(text)`, `check()` (stops here once the run is cancelled). |
| `kit.out` | The run's output folder. |
| `kit.pipe(model)`, `kit.parts(model)`, `kit.decode(model, latents)` | Low level: a model's diffusers pipeline, its loaded parts, its family's `decode` (an error when it has none). |

- **Packages** the code can import, besides Python's own modules.
  Always there: `numpy`, `PIL`, `torch`, `torchvision`, `diffusers`, `transformers`, `accelerate`, `safetensors`, `networkx`.
  With some models: `scipy`, `kornia`, `einops`, `timm`, `sentencepiece`.
  No `soundfile`, `librosa`, `torchaudio`, `cv2`, `moviepy` or `matplotlib`: the kit reads and writes sound, pictures and
  video. What a model of its own environment (a voice, music) uses is there for `kit.run`, not for your code.
  `run_pipeline` checks the imports before anything waits: one that is not there is refused at once with its line and what
  to use instead (`PipelineImports`). An import the code can do without goes in `try` / `except ImportError`.
- **Outputs** are every file `save_*` wrote, in order; when `pipeline` returns a list of saved paths, only those.
  Saving nothing is an error. A name is a file name only (`"../x"` becomes `_x.png` in the output folder); a name
  used twice gets `-2`.
- **Add-ons** per `kit.run`: up to 5 LoRAs, one ControlNet and one IP-Adapter, as in `generate`, with the same
  strengths (`get_guide("addons")`). A ControlNet's map is fitted to the run's size with black bars (the flat normal for a
  union ControlNet's `mode="normal"`); for another normal-map ControlNet, fit the map yourself first:
  `kit.fit(normal, w, h, fill=(128, 128, 255))`.
- **Detectors** (`depth-anything-v2-small`, `dwpose`, `vitpose`: models without a family) run on their own,
  outside the engine; `kit.run` waits for them, and they take no add-ons. Depth Anything makes a control map from
  `{"kind": "depth", "image": picture}` (or `"normal"`); a pose detector from `{"image": picture}`. For masks,
  cut-outs, object removal and captions use the VFX and caption tools, not a pipeline.
- **Agent-made models** (a voice, music) run on their own too and load again at each `kit.run`, unless their recipe says
  `keepLoaded` (`get_guide("models")`): such a one stays loaded until another model runs or the pipeline ends, so put its
  calls one after the other. It holds GPU memory meanwhile: do your own GPU work before it or after another model's step.
- **`kit.pipe` and `kit.parts`** give objects that are only good until another model runs: call it again after
  another model's `kit.run` or a detector's step. Their parts are where this PC's run puts them: on a PC where the
  model does not fit the GPU (`fit: "tight"` in `list_models`) some sit in system memory, and a direct call can fail.
  They are shared with the pipeline's later steps, so put back anything you change (a part's dtype or device). When
  the pipeline ends (done or failed), OVS drops the parts the code got this way, so the next run loads them again,
  clean (a few seconds); `kit.run` steps keep theirs loaded. Never call `from_pipe` or `.to(...)` on a pipe from
  `kit.pipe` (they cast or move every shared part): build another pipeline with its class over `pipe.components`, as
  the refine example below does. Use `kit.run` whenever the model's own inputs can do it.

## Examples

**A photo's shape, a new picture** (photo → depth → SDXL with the ControlNet Union in depth mode). SDXL is brought in
from Hugging Face (`get_guide("bring-models-in")`); its id is the one `list_models` shows.

```python
import math

SDXL = "hf--stabilityai--stable-diffusion-xl-base-1.0"
UNION = "hf--xinsir--controlnet-union-sdxl-1.0"
SHAPES = {"1:1": 1, "16:9": 16 / 9, "9:16": 9 / 16}  # SDXL's Shape choices (its inputs in inspect_model)

def pipeline(kit, inputs):
    photo = kit.open(inputs["photo"])
    ratio = photo.width / photo.height
    shape = min(SHAPES, key=lambda s: abs(math.log(SHAPES[s] / ratio)))  # the nearest: little or no black bars
    depth = kit.run("depth-anything-v2-small", {"kind": "depth", "image": inputs["photo"]})
    net = kit.controlnet(UNION, depth, strength=0.8, mode="depth")
    made = kit.run(SDXL, {"prompt": inputs["prompt"], "aspect": shape, "seed": inputs["seed"]}, addons=[net])
    kit.save_image(made.image(), "picture.png")
```

`run_pipeline({code, name: "Photo shape", models: ["depth-anything-v2-small", "hf--stabilityai--stable-diffusion-xl-base-1.0"],
addons: ["hf--xinsir--controlnet-union-sdxl-1.0"], inputs: {photo: {"asset": "<id>"}, prompt: "..."}})`.

**Generate, then refine** (a picture, then the same model again over it at a low strength, with diffusers' image to
image pipeline built over the loaded parts).

```python
SDXL = "hf--stabilityai--stable-diffusion-xl-base-1.0"

def pipeline(kit, inputs):
    import inspect
    import torch
    from diffusers import StableDiffusionXLImg2ImgPipeline as Img2Img

    first = kit.run(SDXL, {"prompt": inputs["prompt"], "aspect": "16:9", "seed": inputs["seed"]})
    base = kit.pipe(SDXL)  # after the run: this model's loaded parts
    # The class over the same parts moves and casts nothing (from_pipe would cast them all to float32).
    takes = inspect.signature(Img2Img.__init__).parameters
    refine = Img2Img(**{k: v for k, v in base.components.items() if k in takes})
    vae_dtype = base.vae.dtype
    try:
        with torch.no_grad():
            out = refine(
                prompt=inputs["prompt"], image=first.image(), strength=0.3, num_inference_steps=30,
                generator=torch.Generator("cpu").manual_seed(inputs["seed"]),
            )
    finally:
        base.vae.to(vae_dtype)  # diffusers may change the decoder's precision: put it back
    kit.save_image(out.images[0], "refined.png")
```

**Frames into a video** (one picture, then a slow 3-second zoom into it, at 24 frames a second).

```python
def pipeline(kit, inputs):
    still = kit.run("z-image-turbo", {"prompt": inputs["prompt"], "aspect": "16:9", "seed": inputs["seed"]}).image()
    w, h = still.size
    frames = []
    for i in range(72):
        kit.report.progress(i / 72)
        zoom = 1 + 0.15 * i / 71
        cw, ch = int(w / zoom), int(h / zoom)
        box = ((w - cw) // 2, (h - ch) // 2, (w + cw) // 2, (h + ch) // 2)
        frames.append(still.crop(box).resize((w, h)))
    kit.save_video(frames, 24, "zoom.mp4")
```

## Keeping it: techniques

- **Save** a result the user liked: `save_technique({name, description, from: {asset}})`. It takes the card's code,
  models and add-ons, and makes the form from its inputs: an asset input becomes a picture or video to choose, text
  and numbers become fields with the card's values as defaults, and the seed is left out. Or save from parts:
  `save_technique({name, description, code, models, addons?, inputs})`, with the form written as `inspect_model` writes a
  model's inputs (`{id, type: text | choice | integer | number | asset, label, required?, default?, options?, min?,
  max?, accepts?, hint?}`, up to 32). The description says in a sentence what it does and what it needs.
- A name that exists is refused (`TechniqueExists`). `overwrite: true` saves its next version and keeps the old ones:
  ask the user before replacing one they made.
- **List** them with `list_techniques`: each one's form, models, add-ons, `missing` (what is not installed here, and
  how to install it), and the open project's `pin`. `list_techniques({technique})` adds that version's code.
- **Run** one with `run_technique({technique, inputs})` (`technique`: its id or its name): an asset input takes an
  asset id; defaults fill the rest. It answers a job, with `technique` (the version that ran) and `tell` (what to tell the user). The first run in a project
  pins that version for the project, so later runs stay the same even when the technique is saved again;
  `updateAvailable` says a newer one exists, and `update_technique` moves the project to it (offer it, do not do it
  unasked).
- **Refusals.** `TechniqueNeedsModels` lists each install. When only add-ons are missing, `withoutMissing: true` (only
  after the user agreed) runs without them. The code's `kit.lora`, `kit.controlnet` or `kit.ip_adapter` call for a
  left-out add-on then fails ("did not declare"), so ask for an add-on the technique can do without like this:

  ```python
  try:
      extra = [kit.lora("hf--nerijs--pixel-art-xl", 0.8)]
  except RuntimeError:  # left out with withoutMissing
      extra = []
  ```

  `MissingInput` names the input to give.
- `make_again` on a technique's result runs the code of the version that made it; when that version is gone, the code
  on the card (the answer's `technique.note` is `versionGone`).
- `rename_technique({technique, name})` changes the name only (the id stays): when the user asks. Only the user deletes
  techniques.
