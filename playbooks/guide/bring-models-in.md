<!-- ovs-guide: {"title":"Bringing a model in","about":"Bringing a Hugging Face image or video model into OVS on this PC: inspect_model and its verdict, the version to take, install_hf_model for Ready to install, write_family for Needs the agent, the trial, licences and gates, and when to stop."} -->
# Bringing a Hugging Face model in

Use this when the user wants a Hugging Face image or video model in OVS ("this repo", "make videos like this"), asks
whether a model runs on their PC, or a store card says **Needs the agent**. OVS does not ship every model: you bring
the one the user wants in on their own PC, in six steps. Nothing downloads before the user has agreed to exactly what
downloads. Music, voice and other kinds that are not image or video: `find_models(capability)` first, whose ready
connections say the version this card holds, then `write_model` when none fits (`get_guide("models")`).

## The six steps

1. **Ask.** Take the repository the user names (`org/name`). For a goal rather than a name, search with
   `find_models(capability, query)` (`"text-to-image"`, `"text-to-video"`). When OVS's model collection has one for it
   (`source: "verified"`), its connection is ready and picked for this PC's card: `install_model(id)`, no wiring.
   Answers come ten at a time (`more`, `page`), and without a
   capability or query you get the jobs there are models for. Write a connection only when none there fits: it costs the
   user time and tokens that a ready one does not. Then pick two or three candidates (downloads, licence, size) and say why.
2. **Look before downloading.** `inspect_model(repo)` reads metadata only, no weights: `connect`, `why`, `task`,
   `versions`, `best`, `license`, `commercial`, `gated`. It has already found the repository's smaller versions on
   Hugging Face (FP8 made from its own files; GGUF Q8 to Q4 from one repository quantized from it, the most
   downloaded one that holds this model's denoiser, not a whole stable-diffusion.cpp checkpoint, an inpainting model
   or a finetune) and judged each one for this PC.
3. **Judge this PC, in plain words.** Tell the user what will run and how well, with the version you suggest and its
   sizes, in one or two sentences. Read it from the answer:
   - `best`: the version this PC and the user's Quality setting would take. Suggest it unless the user asked for
     something else.
   - each version: `label` (BF16, FP8, GGUF Q8, ...), `sizeGb` (its files, shared parts included), `download` (all that
     comes to this PC, the Python packages that are not here included: tell the user this one), `vramGb`
     (the GPU memory it needs to run fully on the GPU) and `verdict.status`: `installable` (runs on the GPU; `ready`
     once installed), `slow` (runs with part of the model waiting in RAM: minutes per result, not seconds), `tooBig`
     (needs more GPU memory and RAM than this PC has; with `reasons.shortOfRam` the card is enough and only the RAM models
     may use is not: when `enoughWithMore` is true, the user sets "RAM for waiting models" to More in Settings), `notEnoughDisk` (say how much to free), `needsAccount` (see
     Gated models), `unsupportedHere` (OVS does not run it on this PC's GPU, e.g. no NVIDIA GPU) and
     `unsupportedModel` (OVS cannot run this kind of model). When every version is `tooBig`, `unsupportedHere` or
     `unsupportedModel`, `connect` is `"cantRun"` and `why` says why: what the smallest version needs when they are
     too big, else the GPU OVS cannot use here.
   - Say it as the user would: "As it is, it runs slowly here (part of it waits in RAM). The FP8 version is a 34 GB
     download and runs fully on your GPU: I suggest that one." Never ask about precision in the abstract: suggest a
     version and say why; the user may pick another.
   - Every time you pick or install a model, say this in your chat reply to the user (not only in a job log or the
     store): many models have quantized versions (FP8, GGUF Q8 to Q4) that are smaller and run
     fully on the GPU with little loss. When the full model (or the version the user asked for) needs more GPU memory
     than this PC has, say plainly that it will be very slow, minutes per result instead of seconds, because parts
     wait in system RAM, and that with another model loaded it can run the PC out of memory.
     Then take the quantized version that fits (`best`: every part on the GPU with room left to compute), by default; when fp8 and a GGUF both fit, take fp8. Both save memory and neither is faster than the full model where that fits: OVS turns their weights into bf16 on every step. Take a bigger one only
     when the user asks for it after hearing that. For example: "This model is 39 GB and your GPU has 32 GB, so it would run
     very slowly. I'm using the quantized Q4 version (22 GB), which fits." Today's case: Qwen-Image-Edit 2511 as Q8 with a bf16 text encoder
     was 39.5 GB on a 32 GB card, took minutes per picture and crashed OVS; the Q4_K_M version fit.
   - Add the licence (below) and, for a gated model, what the user must do first.
4. **Wire it**, by `connect`:
   - `"ready"` (the store says **Ready to install**): a standard diffusers repository; OVS makes its family itself, no
     code. Once the user agreed to the version and its size, `install_hf_model(repo, version)` with that version
     (`best` unless they chose another).
   - `"agent"` (**Needs the agent**): not a standard repository; `why` says what is different. You write the family
     with `write_family` (see "Writing a family").
   - `"cantRun"` (**Can't run here**): stop; see "When to stop".
5. **Try it small.** Either tool may answer `waitingForUser`: OVS is asking the user in the studio; tell them what you
   asked for and why, and wait. Without `waitingForUser` it has started already (a yes was not needed, or the user lets
   agents install without asking). Then follow the install job (`get_status` lists jobs; `get_job(id, waitSec: 120)`).
   Every install of a family OVS did not ship ends with a trial, one small run (256×256, 2 steps; a video 9 frames).
   The job's result says `trial`: `"ok"` or `"failed: <why>"`; for a family OVS made, `"skipped"` when the user
   stopped the trial (the install is kept). Your own family's job also says `works`; stopping its trial cancels the
   job and keeps nothing (call `write_family` again to try again).
   - `"ok"` means it ran and made something that is not blank, not that it is right. Look at a real result: `generate`
     with the user's prompt, then look at it with `get_frame` once it is on the timeline (`add_clip` inside a run, so
     the user can undo it) or after `import_media` of an output file. Noise, a black or grey frame, stripes or banding
     mean the wiring is wrong (scheduler, sizes, a decoder in half precision), not the prompt.
   - `"failed: ..."`: read the error and the job's log. A generated family cannot be edited: try another version
     (`install_hf_model(repo, version)`), or wire the repository yourself with `write_family`. Your own family: fix it
     and call `write_family` again with the same id.
6. **Keep it.** A family that passed its trial stays: `list_models` shows it, the Generate tab and every agent can use
   it, and OVS picks its version for each PC as for any model. Tell the user it is ready and how to use it.

## Writing a family (Needs the agent)

`write_family(family, familyPy, recipe, example)`:

- `family`: the `family.json`. `{id, name, parts, packages}`; `parts` maps each part's name (as the pipeline calls
  it: `transformer`, `text_encoder`, `vae`, ...) to `{role: "encoder" | "denoiser" | "decoder" | "other", precision?,
  variants: [{id, precision: "bf16" | "fp16" | "fp8" | "q8" | "q6" | "q5" | "q4", format: "diffusers" | "safetensors"
  | "gguf", files: {repo, allow}, file?, vramGb, diskGb}]}`. A `gguf` variant names its `file`, and its `allow`
  includes it. OVS pins each repository to its current commit (a `revision` you give is replaced) and reads the
  download sizes itself. `packages`: each Python package from PyPI by name with its version and licence (no URL, git
  source, path or file; permissive licences only, never GPL; no torch). The engine's own packages (diffusers,
  transformers, accelerate, huggingface_hub, safetensors, gguf, numpy) only by name or with a lower bound
  (`diffusers>=0.43`): every family shares one environment, and while it installs yours OVS holds every package
  already there at its version (the engine's own and those other families use). Yours may add packages but never
  move one: a version that conflicts with what is installed fails the install, and uv's answer in the job's log
  names the package in the way. Pick versions that work with it, or leave the version open.
  List every version the repositories offer for the big parts (the transformer, the text encoder): each GGUF
  quantization (Q8_0, Q6_K, Q5_K_M, Q4_K_M from a quantized repository) as its own variant with its own `file`, not
  only the biggest or the default one. OVS picks the set that fits this GPU with every part on it at once; with one
  big variant per part it has no choice but to park parts in system RAM, which is slow and can run the PC out of RAM.
  In `load_part`, load the variant's own `file`, never the first `*.gguf` a glob finds.
- Whose code: wrap the makers' own code rather than writing the model again. Their classes in `diffusers` or
  `transformers` first, then their own package on PyPI (the one their page names), else the part you need from their
  repository, put into `family.py` with their copyright and licence named, if the licence allows it. Take it from them, never a port or copy by
  somebody else, however good it looks.
- **Everything the model takes.** The connection is for whatever the user makes with this model later, not only for today's
  request. Before you write it, list the model's inputs from the model card **and** from the call of the makers' own code
  (its `__call__` or pipeline blocks, its reference classes): first and last picture, reference pictures, reference
  clips (movement, camera), sounds, a mask, a negative prompt, length, size, frame rate, seed. Give each its input in
  the recipe, with the makers' limits in its `hint` ("up to 3 clips of 2 to 15 s"); several of a kind are several
  inputs (`clip1`, `clip2`, `clip3`). An input the weights here do not have, or that cannot run on this PC, stays out and
  is said in `notes.leavesOut` with why: `["Reference clips: out of memory on 32 GB, tried at 480p"]`, `[]` when nothing
  is missing. OVS refuses a new connection that does not say it, and shows the list on the model's card, where the user can ask an agent to add
  it. Never leave one out in silence: the user finds out in the middle of their work. Try each kind of input once after
  the trial (`generate` with that input), a clip too.
- The decoder (VAE, vocoder) loads in float32: give its part `"precision": "fp32"`, and never cast it to bfloat16 or
  float16 in `family.py`. In half precision it adds noise (banding in pictures, hiss in audio). The rest may stay in
  half precision.
- `familyPy`: the `family.py` source:

  ```python
  CLASSES = {"transformer": "diffusers:FluxTransformer2DModel", "vae": "diffusers:AutoencoderKL"}  # "library:Class"
  def load_part(part, variant, path): ...  # optional: load one part yourself (else the engine's own loading)
  def build(parts, files): ...             # the pipeline from the loaded parts; files["shared"] = the shared files
  def run(pipe, inputs, out, report): ...  # write into out; return {"kind": "image"|"video", "files": [...], "seed": seed}
  ```

  `report` gives `progress(0..1)`, `message(text)`, `check()` (stops a cancelled run), `place(part)`, `use(part)`
  (the part on the GPU, right before it computes), `park(part)`, `offload(part)` and `drop(part)`. When the pipeline is a diffusers
  one and only the loading differs (an FP8 single-file checkpoint, say), reuse OVS's generic module:
  `from ovs_engine import generic` and `build, run = generic.family("diffusers:<Pipeline>", "image")` (or
  `"video"`), plus your `load_part`.
  `build` can run again on parts that are already loaded (after the engine restarts, or when a part is reloaded):
  anything it does to a part (a forward hook, a wrapped `vae.encode`) must happen once only. Mark the part
  (`vae._ovs_wrapped = True`) and skip it the next time; a wrapper around its own wrapper breaks every later run.
  Memory while a run works: the parts take turns on the GPU, and system RAM is the limit to watch (a PC has 32-64 GB
  and the engine parks parts there). A part used once per run, such as a big text encoder that only reads the prompt,
  is parked with `report.park(part)` right after its use when it is a GGUF read memory-mapped (below): parked, it
  points back at its file's pages and holds no copy in RAM, so the next clip of a queue does not read it again. A part
  that is not (a safetensors part loaded in bf16 or fp8) is freed with `report.drop(part)` instead: parked, an 18 GB
  copy sits in RAM beside the denoiser for the whole run and can run the PC out of memory; the next run loads it again.
  After a drop the engine builds the pipeline again on the next run, so a hook added once (by the `_ovs_wrapped` rule)
  must read the run's pipeline, never the one it saw when added: keep it in a module variable that `run` sets first
  (`_ACTIVE["pipe"] = pipe`). While loading, never hold two copies of the weights (`del` the raw state dict once
  converted). Read a GGUF file memory-mapped: diffusers' `load_gguf_checkpoint` copies every tensor into RAM
  (`tensor.data.copy()`), which took an 18 GB text encoder to 35 GB of RAM while loading; build the state dict from
  `gguf.GGUFReader(file).tensors` with `torch.from_numpy(t.data)` (wrapped in `GGUFParameter` for quantized types)
  instead, so the weights stay in the file until they move to the GPU.
  Free such a part at the first step after its use, whichever that is: when a picture input adds a step (the
  keyframes' VAE encode between the prompt and the denoiser), a hook that parks "every other part" there must free
  the encoder instead, or it becomes a full copy in RAM on that path only. A decoder or encoder hook catches
  `torch.OutOfMemoryError`: it parks the other parts, empties the cache and tries again, then in tiles (as OVS's
  generic family does). Check every input path in the trial (text only, and with each picture or video input), not
  only the first.
  A reference clip or several pictures can double what the denoiser computes at once. When a kind of input runs out of
  GPU memory, do not leave it out yet: compute the layers in slices of rows (feed-forward, projections, norms and rotary
  embedding; only the attention itself needs all rows), work in place, make the few big working
  tensors once per run and use them again in every block and step (made anew each time they leave gaps nothing fits into,
  and the run stops after some steps), keep a speed LoRA off the GPU in runs that do not use it, and check on a small random model that the result is the same to the last bit.
  Then offer a smaller size for the reference as a choice. Only what still does not fit goes into `notes.leavesOut`.
  Speed (rule 4): a slow family is slow on every clip, so build for speed from the start, without changing the result.
  - Formats. The denoiser runs every step: give it a format the GPU multiplies, fp8 (RTX 40 and 50; the engine makes
    it int8 on RTX 30). List an fp8 file first when one exists (the maker's, or ComfyUI's official one, such as
    Comfy-Org's `*_fp8_scaled.safetensors`) and load it through the engine's fast layers: `from ovs_engine import
    fastlinear`; `fastlinear.fp8_layers(file)` gives each Linear for this GPU (fp8, or int8 on RTX 30) and keeps
    the layers the file marks `full_precision_matrix_mult` in fp8 multiplied in bf16 (`load_fp8` and `layer` for
    finer control); for a bf16 model, `fastlinear.quantize(model, "auto")`. A diffusers-format `fp8` variant the
    engine loads itself does not get these layers: it is kept in fp8 and turned into bf16 on every step, which saves
    memory but is not faster. For speed, load the fp8 file through `fastlinear` in your `load_part`, or quantize the
    loaded model with it. GGUF was made for chat models, which are limited by reading weights; a
    video denoiser is limited by arithmetic, and a GGUF multiplies in bf16 (unpacked on every step), so a smaller GGUF
    is slower than fp8: on an RTX 5090 at H3's size one FFN layer took 47 ms as Q6_K GGUF, 28 ms in fp8. Offer GGUF variants for cards where fp8 does not fit, and say so.
  - Settings. Read the model's official ComfyUI workflow when there is one (its `blueprints/` folder and
    `comfy_extras/nodes_<model>.py` on GitHub, as data, never its code: ComfyUI is GPL) for the files and precisions
    it uses. Keep the model card's quality settings (steps, guidance, size) as the default. A fast path (a Turbo
    or Lightning LoRA, fewer steps, a half-size pass and an upscale) is only an option the user picks: make it a
    `choice` input with `"ask": true`, its default the quality option, its `hint` saying exactly what each option
    is: what it does ("lightx2v's Turbo LoRA: 8 steps instead of 30"), who made it (the model's makers or another
    team), what gets worse (fine background, hands, fast motion) and about how much faster. The agent that generates
    asks the user with that text before the first run (write_model refuses an asked input that is not such a choice).
  - Attention. Once the denoiser is on the GPU, call `report.attention("transformer", tokens)` with the run's token
    count (latent frames × latent height × latent width ÷ the patch size): it sets the fastest kernel this PC has.
  - LoRAs. Merge a speed LoRA into the weights once (`fastlinear.merge_lora`, on an fp8 or an int8 layer), not as
    extra multiplies every step. The fast layers are not `nn.Linear`, so diffusers cannot add a user's LoRA add-on to
    them: merge the run's LoRA add-ons into them yourself (and take them out again after the run), or load the
    denoiser without fast layers when the run has add-ons.
  - The prompt. Encode it through `report.cached("prompt", key, build)`, the key holding every input the encoder
    reads (the prompt, a negative prompt, the length, hashes of input pictures); the engine adds the family, its parts
    and the run's add-ons. A retake or a new seed skips the encoder. Keep the cached tensors on the CPU.
  - Time it. Call `report.phase("prompt")`, `report.phase("steps")` with `report.step()` after each denoiser step,
    and `report.phase("decode")`: the engine adds `timing` to the result and `inspect_model({model})` shows `speed`. Compare
    seconds per step with ComfyUI's for the same model and size when you can, and tell the user if yours is slower.
  - Decoders keep fp32 compute unless the VAE's maker says fp16 or bf16 is safe or a side-by-side trial shows no
    banding. Never call `torch.cuda.empty_cache()` or `gc.collect()` on the normal path: the engine does it after a
    real free.
  Rules history: `write_family` stamps the current number into the family. A family written by older rules keeps its
  old code when OVS updates, and `inspect_model({model})` shows it with `rulesBehind` (the lines below it has not had; `caution` in `list_models`). Before
  such a model is used for the user's work, or when the user asks, update its `family.py` for those lines and
  `write_family` it again (the trial runs again and the new number is stamped); tell the user in one line that you
  updated the model and why.
  - 1: everything before OVS 0.1.3.
  - 2: Free a part used once per run (a big text encoder) with report.drop after its use; read GGUF files
    memory-mapped; hooks follow the run's current pipeline.
  - 3: Free such a part at the first step after its use on every input path; encoders and decoders retry on
    out-of-memory (park the rest, then tiles); try every input path.
  - 4: Give the denoiser a format the GPU multiplies (fp8 through ovs_engine.fastlinear; GGUF only where fp8 does
    not fit); park a GGUF part after its use instead of dropping it; cache the encoded prompt with report.cached; call
    report.attention on the denoiser; merge speed LoRAs once; report phases and steps (report.phase, report.step);
    no empty_cache or gc.collect on the normal path; keep the model card's quality settings and offer a fast path
    only as an option.
  - 5: A fast path (a Turbo or Lightning LoRA, fewer steps) is a choice input marked ask, its default the model card's
    quality and its hint saying what each option is, who made it, what gets worse and how much faster; the agent asks
    the user before the first run.
  - 6: Give the user every input and setting the makers' model takes (first and last picture, reference pictures,
    clips and sounds, a negative prompt, length, size, seed), not only those the first request needs; what stays
    out goes in notes.leavesOut, with why.
- `recipe`: what the Generate tab and `list_models` show: `id` (the family's), `name`, `kind` and `output` (`image` or
  `video`), `capabilities`, `summary`, `family: <id>`, `files` (the shared files: `model_index.json`, scheduler,
  tokenizers, configs), `inputs` (`prompt` and the settings the model card recommends) and `guide` (how to prompt it,
  from the model card, with the link). An input's `type` is `text`, `asset`, `choice`, `integer` or `number`; a file
  input (picture, video, audio) is `"asset"`, and `run(pipe, inputs, ...)` gets it as a dict
  `{"asset": "<id>", "path": "<absolute file path>"}`, not a bare path.
- `example`: the inputs of one small try. The trial always runs at 256×256 with 2 steps (a video 9 frames), whatever
  the example says; its other inputs (the prompt, a seed, your model's own settings) are used as given.

Read the model card first (its pipeline, recommended steps, guidance and sizes) and apply its settings. Read how to
use it too (the card's prompt section and examples, the maker's prompting guide: `read_model_docs({"repo": repo})` gives them
whole, part by part; read those marked needed to the end) and pass that, with `leavesOut`, as `notes` to `write_family`
(for a model from `install_hf_model`: `set_model_guide(model, notes)` once it is in): every agent gets the notes before it
first uses the model. `get_guide("models")`, Notes on a model, says what to write. OVS asks the
user before anything downloads or runs (`waitingForUser`; the code runs inside the OVS engine), and again after any
change to a family that works.

## Licences

Say the licence before the download, from `license` and `commercial`. They are all you need: do not open the licence's page
yourself (your app may ask the user before every page, and nobody may be there to answer).
- `commercial: true`: fine for any use.
- `commercial: false`: say plainly it is not for commercial use (results may not be used in paid work).
- no `commercial` (a licence OVS cannot read, often `other`): say the user should read the licence on the model page
  before using results commercially.

## Gated models

`gated: true` means Hugging Face lets only a signed-in user who accepted the model's terms download it. The user
connects their account in Settings › Accounts ("Sign in with Hugging Face") and accepts the terms on the model's page.
`inspect_model`, `install_hf_model` and `write_family` answer `NeedsAccount`, `AcceptTerms` or `NoGatedAccess` (with
`url` and `settings` when there is one): tell the user what to do, then try again. Never ask for a token in chat, and
never get around a gate with a community re-upload of the same model.

## When to stop

Stop and explain, in plain words, when:
- `connect` is `"cantRun"`: say `why` and what would make it run (a GPU with that much memory, more RAM, an NVIDIA
  GPU, free disk), and offer a model that does run here (`find_models`).
- the only versions that run are `slow` and the user wants many results: say so before installing.
- a family still fails after two or three fixes: say what you tried and what failed; leave the user's PC as it was
  (nothing more downloads).

## Add-ons

A model can take add-ons: LoRAs (a style or subject), ControlNets (follow the shape of a picture) and IP-Adapters (look
like a reference). `get_guide("addons")` has the whole story; in short: `find_addons(family)` (verified ones first),
say the licence label to the user, `install_addon` (OVS asks the user unless it is verified and ungated), then
`generate(..., addons: [{id, strength?, image?, mode?}])`. A ControlNet's `image` is the control map, fitted to the run's size with its aspect kept
(letterboxed; make the map from a photo or clip frame with `make_control_map`, look at it with `get_control_map`, fix a pose
with `set_pose`); a union ControlNet needs a `mode`; one ControlNet and one IP-Adapter per run, up to 5 LoRAs. A model your agent
made (`write_family`) takes no add-ons. Nothing adult unless the user turned it on; only the user imports or removes
add-ons.

## A worked example

The user: "Bring in black-forest-labs/FLUX.1-dev." It is gated, and no Hugging Face account is connected yet, so
`inspect_model` answers `NeedsAccount` with the model's `url` and `settings`. Tell the user: "FLUX.1 [dev] is gated:
connect your Hugging Face account in Settings › Accounts ("Sign in with Hugging Face"), then accept its terms on the
model page (the url). Tell me when that is done." Once they have, call `inspect_model` again (it answers
`AcceptTerms` if the terms are still not accepted). Now it answers `connect: "ready"`, `gated: true`,
`license: "other"` with no `commercial`, and four versions (the numbers here are only an example: quote the
inspection's own):

| Version | Download | GPU memory |
| --- | --- | --- |
| BF16 | 34 GB | 24 GB |
| FP8 | 34 GB | 12 GB |
| GGUF Q8 | 23 GB | 13 GB |
| GGUF Q4 | 17 GB | 7 GB |

- **A 32 GB card**: `best` is `bf16` (`installable`). "FLUX.1 [dev] runs fully on your GPU as it is: a 34 GB
  download, about 24 GB of GPU memory. Its licence is not a standard one OVS can read: read it on the model page
  before using results in paid work. Shall I install it?" On yes:
  `install_hf_model("black-forest-labs/FLUX.1-dev", "bf16")`, follow the job, check the trial, look at a first real
  picture.
- **An 8 GB card** (64 GB of RAM): BF16 is `tooBig`, FP8 and GGUF Q8 are `slow`, GGUF Q4 is `installable`; `best` is
  `q4`. "As it is, FLUX.1 [dev] is too big for this PC. The smallest version, GGUF Q4, is a 17 GB download and runs
  fully on your GPU, with slightly less detail than the full model. (Read its licence before paid work, as above.)
  Shall I install that one?" On yes: `install_hf_model("black-forest-labs/FLUX.1-dev", "q4")`.
