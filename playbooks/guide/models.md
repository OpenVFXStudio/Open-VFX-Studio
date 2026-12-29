<!-- ovs-guide: {"title":"Making media with models","about":"Generating images, video and captions with local models (list_models, install_model, find_models, install_hf_model, generate), and making a model OVS cannot run yet work (write_model), also for a tool of OVS that needs one (Follow object, Remove noise); making a generated asset again from its recipe card (get_recipe, make_again); looks, saved sets of ingredients (list_looks, save_look, update_look, rename_look, generate with look); where pipelines and techniques start (get_guide(\"pipelines\"))."} -->
# Making media with models

Making media (free local models on the user's GPU, no ComfyUI): `list_models(capability?, installed?, query?)` shows what
can run here ("text-to-image", "text-to-video", "speech-to-text"), a line each: what it makes, installed or not, whether it
fits, and whether it has notes. `inspect_model({model})` gives everything about one: inputs, guide, notes, size, speed, licence.
`install_model(id)` installs one (tell the user its `download`, all that comes to this PC; free reviewed models need no extra permission).
When a model is bigger than this GPU, say in your chat reply that it has quantized versions and that the full one would be very
slow here, and take the quantized version that fits (`get_guide("bring-models-in")`, step 3).
Music, voices, sound effects and other kinds come from models brought in with `write_model`; the ones already on this
PC are in `list_models` (kind `audio`). When nothing installed makes what the user asks for (a sound effect, a voice,
a kind of picture), find a model that does (`find_models`, Hugging Face) and bring it in (`write_model`, or
`get_guide("bring-models-in")` for an image or video model), or use a file the user has: never tell the user OVS cannot
do it, and never put a hand-made stand-in (a sound synthesized in a script) in its place unless the user asks for that.
Before `generate`, read the model with `inspect_model({model})` and write the prompt and inputs the way its `guide` and
`notes` say (both come from its makers' documents). The first `generate`, `run_pipeline` or `run_chain` of a session that
uses a model whose notes you have not read starts nothing and answers `started: false` with the notes under `read`: this is
no error. Read them, change your inputs to follow them, and call again (once per model and session). When a model's notes
are `"none yet"`, writing them is your first task, before its first use: Notes on a model, below.

**Notes on a model.** What its makers know about using it, saved once with `set_model_guide(model, notes)` (or `notes` in
`write_model` and `write_family`) for every agent after you. **Read the makers' own documents to the end**, not a summary of
them: `read_model_docs({"model": id})` (or `repo`) lists the model card, the prompting and usage guides and those on the
GitHub page; `read_model_docs({"url": url, "part": 1})` gives their text as it stands, part by part. Read every document
marked `needed` to its last part, and the others where they speak of prompts or settings. Your own web reader often answers
with a summary: use it only for a page that is not in the list (the makers' own site, a paper), and ask it for the whole
text. OVS keeps which parts it gave: notes saved before the last one are `"partly read"`, and so are those from before OVS gave
documents. For such notes read what is missing and add it before the model's next use. Write only what the makers say, or what
you saw here and say so; leave a field out rather than guess. Every field is optional:
- `prompting`: how to write for it: structure, order, length, language, tags and where they go, words that help or hurt.
- `examples`: the makers' own examples, whole and word for word, not shortened, as inputs of this model
  (`{what, inputs: {prompt: "...", steps: 30}, source: link}`): two or three that differ. The most useful part: imitate them.
  OVS looks whether they stand in the documents. One of your own that worked here has `source: "tried here"`.
- `settings`: what each input does to the result, its recommended value and range, and what goes wrong outside it.
- `weaknesses`: what it gets wrong (hands, long text, a language, a cut-off last word), with the way round it if they give one.
- `takes`: how to pick a take: what to look or listen for, and what to change when none is good (another seed first, or a
  lower temperature, a shorter line).
- `leavesOut`: what the makers' model can take or do and OVS's connection does not (read the adapter or the inputs), each
  with why: nobody then writes a prompt for a feature that is not there, the user sees it on the model's card, and the
  next agent can add it. `write_model` and `write_family` refuse a new connection without it (`[]`: it offers everything).
- `sources`: every document you read: `{title, url, read: "2026-12-22"}`, so the next agent sees how old the notes are.
Fields you give replace those saved, the others stay. After a result taught you something the documents do not say, add it.

**Several takes.** `generate({model, inputs, takes: 3})` (2 to 4) starts that many at once, each with its own seed;
`get_job({ids, waitSec})` answers with all of them together, and you keep the best by the notes' `takes`. For speech do it
by default for a line that matters: takes of the same line differ in tone, pace and mistakes. Every take is an asset; put only
the one you keep on the timeline. The model needs a `seed` input. A model with its own
adapter (most voices) loads once for each take: for many lines, a pipeline with `keepLoaded` is faster.

**Asked inputs (quality or speed).** An input marked `ask: true` (`inspect_model`) trades quality for speed (a Turbo or
Lightning LoRA, fewer steps). Before the first `generate` with that model in a project, ask the user which option, and
tell them exactly what each one is, from its `hint`: what it does, who made it (the model's makers or another team),
what gets worse (fine background, hands, fast motion) and how long each takes on this PC (from the model's `speed` in
`inspect_model`: seconds per step times the steps, plus loading and decoding; say it is a guess when there is no record).
For MiniMax H3, for example: "Full: MiniMax's own settings, 30 steps, about 9 minutes here. Turbo: lightx2v's Turbo LoRA
(another team's), 8 steps, about 4 minutes; fine background, hands and fast motion can break." Never pick the fast one
yourself. Keep the answer for the rest of the project; ask again for another model or when the user changes their
mind. With no one to ask (a scheduled or unattended job), use the default (the quality one). When you report a result,
say which option it used.

Voice lines a model makes can come out at very
different loudness (20 dB apart): after adding narration, or when the user says lines are too quiet or too loud, call
`level_audio` on the narration track (or the clips) to set every line to one loudness. `find_models(capability?, query?)` also searches Hugging Face (masks/SAM, depth, background removal, more) and gives
each model's status on this PC, ten at a time, those that run here first (`more`: how many are left; `page: 2` for the
next). With neither it says which jobs there are models for; a capability nobody has gets the names there are; install only `installable` or `slow` ones, and never try to get around a refusal.
A model OVS has not verified goes through `install_hf_model(repo)`: OVS asks the user in the studio, so tell them what
you asked for and why, and check `list_models` once they answered. (With "Let agents install without asking" on in
Settings, nothing waits: the answer is the install job. Say what you installed.) For a Hugging Face image or video model (or
whether one runs on this PC), follow `get_guide("bring-models-in")` first: `inspect_model` says how it runs here and
which version to take before anything downloads. For a LoRA, ControlNet or IP-Adapter, follow
`get_guide("addons")`; `generate(model, inputs, addons?)`
starts a job; `get_job` gives the new asset ids (put them on the timeline with `add_clip`) or, for captions, how many
caption items were added under the clip they came from. Place the clip first: for a file that is not on the
timeline (a voice take you want to check), or where captions are already, nothing goes on the timeline and the result's
`lines` are what it says, with times from the start of the file. Write prompts as full sentences: subject, action, setting,
light, camera.

**Look before you show it.** A result that ran is not yet a good one. Look at it large: faces, hands and writing, things that
melt into each other, what the prompt asked for and is missing; in a clip its first, middle and last frames and the fastest
moment. When something is wrong, change what caused it (the prompt, a setting, the input picture) and make it again, but ask
first when that costs money or a long run. Never pass a flaw over in silence.

**Choosing a model.** Before the first picture, video or voice of a kind in a conversation, decide which model makes it:
- The project uses a style (`get_status`): take the models in the style's needs, without asking.
- The user named a model, or a look you use names one: take it.
- The user already chose one earlier in this conversation: keep it for the rest of this conversation, so the shots
  match, without asking again.
- Otherwise ask, every new conversation. OVS has no default model: never take one only because it is installed,
  verified or listed first. Look at what is installed for that kind (`list_models`) and at what is new and in use on
  Hugging Face: `find_models(capability, sort: "trending")` first (new models people use now), then
  `find_models(capability, sort: "newest")` (the latest, only ones people have started to like). Judge by
  `createdAt`, `likes` and `downloads` (a new model has few downloads yet; a re-upload or a finetune of an older
  model is not a newer model), and judge two or three with `inspect_model`: how new it is, its licence, how good it is (its card, a
  public leaderboard), what it is good at (photo, illustration, lettering, a style), and the version that fits this
  GPU with its size. Then ask the user in your chat reply, one short message: the installed ones and the newer
  candidates, each in a line, which one you suggest and why. For example: "Installed: Z-Image Turbo (fast photos).
  Newer: Qwen-Image 2512 (better at lettering, 18 GB in the version that fits your GPU) and FLUX 3 Klein (12 GB). I
  suggest Qwen-Image 2512 for this poster. Which one?" Nothing downloads before the user answers.
- Say which model you use in your chat reply when you start, in a few words ("Making it with FLUX 3 Klein: it draws
  lettering better").

**How OVS runs models.** Some models (Z-Image Turbo today) run in OVS's model engine, which keeps them loaded:
- Only the first `generate` after a while is slow (loading, tens of seconds); the next ones start in seconds. Make
  several in a row when that helps (variations with different seeds, every shot of a list) rather than one at a time
  with long pauses. After the idle time the user set (15 minutes by default) OVS unloads them.
- OVS picks the version of each part that fits this PC's GPU (full precision, FP8 or GGUF) at install and at every
  run; `list_models` already judges a model by that. You choose nothing: never ask the user about precision.
- `fit: "tight"` in `list_models` (`slow` in `find_models`) means it runs with part of the model kept in system
  memory (minutes, not seconds): tell the user before a long batch.
- `get_status` has `engine`: `parts` (what is loaded, where, its size), `busy` while a generation runs,
  `installing` while a model is being installed (generations wait for it). Other GPU work (masks, the Select tool)
  takes the GPU from the engine by itself.
- A model's `note` (`inspect_model`, `find_models`; `caution: true` in `list_models`) is a caution to pass on (e.g. an
  agent-made model that loads its decoder in half precision, which adds hiss or banding): offer to fix it with `write_model`.

**Recipe cards (making it again).** Every picture or video `generate` makes keeps a recipe card in its asset
(`meta.recipe`): the model and its version, the variant of each part that ran, the add-ons, every input (assets by id),
the seed and size. `get_recipe(asset)` shows it (with `made`, what was asked); an asset OVS did not generate, or one made
before cards, has none and cannot be made again. `make_again(asset, mode)` runs the card again as a new, undoable asset:
`exact` (the same model, inputs, seed, add-ons and part versions), `more` (`count` 1 to 4, new seeds: "more like this") or
`change` (`inputs` laid over the card's, e.g. a new `prompt`: "change the prompt"). It answers the job like `generate`
(`more` with several: `id` is the first, `jobs` has every id; `get_job({ids})` waits for all of them), so it is a `run_chain`
step (inside a chain `count` must be 1: a step waits for one job). Use it instead of `generate` when the user says "again", "more like this" or "same but ...": you need not
copy the inputs. A refusal says what is missing: install the model or add-on, an input picture that is gone (use
`change` with assets that exist), a guide map that is gone (`change` cannot bring it back: make a new map with
`make_control_map` and call `generate` with the card's settings and the new map, or `generate` without that guide), or a part version that is not installed: install that version (`install_hf_model(repo, version)` for
a Hugging Face model, once the user agreed to the download) or, for `exact` only, pass `allowNotExact: true`, which
runs the best one installed. The new asset's card (`get_recipe`) says when it may differ from its source:
`notExact` (a part ran on another variant than the card's) and `approximate`: `familyChanged` (the model family's code
changed), `addonChanged` (an add-on was reinstalled at another version), `noSeed` (the card had no seed, so the engine
picked one) or `olderEngine` (the Python packages changed). Tell the user in plain words when either is set.

**Looks.** A look is a named set of ingredients kept for every project: a model, add-ons with strengths, a style text
joined to prompts, reference pictures and default settings. `list_looks` shows them (and, for this project, which
version it uses: when that is an older one, its ingredients are what you see, and `next` says so). Save one from a result the user likes (`save_look({name, from: {asset}})`: it takes the card's model,
add-ons, guide and reference pictures and settings, not the prompt or seed) or from ingredients (`save_look({name, model,
addons?, style?: {before?, after?}, references?: [asset ids or {asset, addon}], defaults?})`; the pictures are image
assets of the open project and are copied into the look; each goes to a ControlNet or IP-Adapter among `addons`, one
picture each, named with `{asset, addon}` when two could take it: a picture no add-on takes is refused). Saved from a
picture made with a look, the new look keeps that look's style text. A name that exists is refused: ask the user before
`overwrite: true`, which saves its next version and keeps the old one. Use a look with `generate({look, inputs})`: leave
`model` out (a look belongs to one model; another is refused), and your `inputs` and `addons` win over the look's; the
look's style text is joined around your prompt. The first generation with a look pins its version for the project, so
later ones stay the same even when the look is saved again; `list_looks` shows `updateAvailable` and `update_look`
moves the project to the newest version (new generations only; existing assets keep their cards): offer it, do not
do it unasked. The answer's `look` says what the look did and `tell` lists what to pass on to the user:
`without` (add-ons left out because they were missing or do not fit the model: only with `withoutMissing: true`, which you use only after the
user agreed), `notExact` (the pinned model versions were not all installed, so the best installed ran), `familyChanged`
(the model's code changed since the project started using the look, so results may differ) and `droppedDefaults` (a
default the model no longer takes). A refusal says what to do: `LookAddonMissing` (install the add-on or ask about
`withoutMissing`), `ModelNotInstalled` (install the look's model), `LookDeleted` (the user deleted it: generate without
`look`, or save a new look). `rename_look({look, name})` changes a look's name only (its id stays): when the user asks.
Only the user deletes looks.

**Pipelines and techniques.** When one model (with add-ons) or a look cannot make it (several models in a row, a step
between them, frames made into a video), write a pipeline: Python code OVS runs in its engine (`run_pipeline`). Keep
one that worked as a technique the user can run again (`save_technique`, `list_techniques`, `run_technique`). Read
`get_guide("pipelines")` first.

**Making a model work (write_model).** When the user wants something no model in `list_models` or `find_models` makes
(e.g. music or voice), you can make one run on this PC. **Look in the model collection first:** `find_models(capability)` with
the job (`"clean-sound"` for noise removal, `"track-points"` for following a point, or any capability) lists its ready
connections (`source: "verified"`), already as the build for this PC's card. Take one that says `tried` with
`install_model(id)`. Some come in several `versions` of their weights, the best first, for cards of different sizes: OVS worked
out which one this card holds (`version`). Say that one to the user with its download and what it loses (its `limits`), ask
once, and install it: "Your card has 16 GB, so I suggest the 2-bit version, 13 GB to download. Shall I install it?" Do not
work the sizes out yourself, and do not offer one that does not fit. When none fits (`tooBig`), say so and name another
model for the same job that does. A run that was out of graphics memory says which smaller version helps: offer it
(`install_model(id, version)` puts it in the place of the one there). **`canTry`** in the install's
result: it is made for this kind of PC, but nobody ran it on one yet. Do not warn the user; make something short with it before
the work that counts (they may also press Test in the studio). **When it fails, mend it:** `inspect_model({model})` gives the
error of its test (`trialError`) and its code (`adapterFile`: read it, never change it, OVS checks that file). Find the cause,
then bring in a mended copy with `write_model` (the recipe's files, packages and inputs, your adapter, an id of its own), which
OVS tries at once. When the model cannot run here at all, say why and name another. Write one yourself only when none there does the job or runs here:
1. Find a model on Hugging Face (`find_models(query)`) and read its official documentation (the model card, the
   repository README): its licence, how to use it, its recommended settings, how to prompt it, every repository file
   it loads and every Python package it needs. A gated model (Hugging Face asks for an account and for accepting its terms) works only from its official repository and once the user has connected their account: see "Gated models" below.
2. Choose the size for this PC: `inspect_model({repo})` lists the model's own weights and the smaller ones made from it, and marks those
   that are `tooBig` here. Take the makers' own where they fit, else the biggest smaller one that does with the model's other parts, and
   that your adapter can read (a GGUF of an unusual network needs a reader you would have to write: say so). Nothing goes into RAM to
   make it fit: that is far too slow. When none fits, say so plainly and name another model. Then tell the user which model and which
   size, what the smaller one loses, its licence (say if it is not for commercial use) and its download, and ask once.
3. `write_model(recipe, adapter, example, notes)`. `notes`: what those documents say about using it (Notes on a model,
   above); write them now, while you have them open. The recipe lists everything it downloads:
   - `files`: each repository with `allow` patterns made of file names and `*` only (`"*.json"`,
     `"text_encoder/*"`; no `?`, `[ ]` or a trailing `/`), so the user sees exactly what downloads;
   - `python.packages`: packages from PyPI by name, with versions (no web address, git source, path or file, no pip
     options, no torch or torchvision). **Whose code:** wrap the makers' own code rather than writing the model again.
     Their package on PyPI, when they have one: take the name from their page, as another with a similar name may be a
     stranger's. Code that is only in their repository goes into `adapter.py` itself: the part the model needs, with their
     copyright and licence named, if the licence allows it. Take it from them, never a port or copy by somebody else, however good it looks;
   - `python.torch` (true or false) and, only if the model needs a specific one, `python.torchVersion`: OVS
     installs PyTorch built for this GPU;
   - `vramGb`: the GPU memory it needs to run. Where a kind of PC needs another amount (a Mac often computes in full
     precision and needs twice as much), `vramGbOn` says it: `{"mac": 8}`; keys `windows-nvidia`, `windows-none`,
     `linux-nvidia`, `linux-none`, `mac`. Only what was measured or what the documentation says, never a guess.

   - `inputs`: each `{id, type, label, ...}` with `type` one of `text`, `asset`, `choice` (with `options`), `integer`
     or `number`; any other type is refused. A file the user picks (a voice sample, a picture, a video) is
     `"asset"`, never `"audio"` or `"image"` (add `accepts: ["audio"]` to limit its kind). An asset input reaches
     `generate(inputs, ...)` as a dict, not a path: `{"asset": "<id>", "path": "<absolute file path>"}`; read
     `inputs["voice"]["path"]`. Make an asset input optional (not `required`) so the example's try can run without it.

     **Everything the model takes**, not only what today's request needs: list the inputs from the model card and from the
     call of the makers' own code (a voice sample, a second speaker, reference pictures, clips and sounds, a language, a
     negative prompt, length, size, speed, seed), and give each one, with the makers' limits in its `hint`. What cannot
     be offered here goes in `notes.leavesOut` with why. Never leave one out in silence: the user finds out in the middle
     of their work.

   - `guide`: how to use and prompt it, from that documentation (prompt style and language, recommended settings,
     what it is bad at), with the link. Every agent that uses the model later reads it.

   The adapter applies the documentation's recommended settings, defines `generate(inputs, out, report)`, writes its files into `out` (nowhere else) and returns
   `{"kind": ..., "files": [names in out]}`. Load model files with `ovs_engine.util.model_dir(repo)` (runs are
   offline: anything the recipe does not list fails), and use `ovs_engine.util.ffmpeg()`, never an ffmpeg from pip.
   It has no `libx264` and no `libopenh264`. For H.264 take the first that works of `h264_nvenc`, `h264_qsv`, `h264_amf`, `h264_mf` (on a Mac
   `h264_videotoolbox`), else `mpeg4`.
   Read the pictures of a video the user picks with `ovs_engine.frames.decode(path, folder)`: `(PNG files, fps)`, in step with its
   sound. In a screen recording one picture may stand for many seconds; taken one by one they come out as a far too short video.
   Load the decoder (VAE or vocoder) in float32 (`torch.float32`), never bfloat16 or float16: in half precision it
   adds noise (hiss in audio, banding in pictures). The rest of the model may stay in half precision.

   **`keepLoaded`.** Each `generate` runs in a new process and loads the model again. For a model a pipeline calls many
   times (a voice, line by line) put `"keepLoaded": true` in the recipe: a pipeline then keeps one process for its calls,
   until it ends or another model runs. Only when both hold: the adapter loads the model once into a module-level variable
   (`if "m" not in _STATE: _STATE["m"] = load()`), and a call gives what it gives in a new process: it seeds every random
   generator it draws from, after loading, and leaves nothing behind that changes the next call (a cache is emptied or
   keyed by its input; nothing patched or set per call stays). Check it once: a pipeline that makes line A, line B and A
   again with the same seed gives the same file for both A. Without `keepLoaded` nothing changes.
4. OVS asks the user (`waitingForUser`): tell them and wait; when they let agents install without asking, the answer is
   the job itself. Then `get_status` / `get_job` on the install job:
   `works: true` with what the try made, or the error and `logTail`. While it is being made, fix and call
   `write_model` again with the same id: a fix that downloads nothing new goes straight to a try; one that downloads
   more asks the user again. If the answer has a `note` saying your version was not taken, the previous one is still being
   tried: wait for that job, then call again. Any other note is advice (the model still goes on). Never get around a refusal.
5. Once it works it is a model like any other (`list_models` shows it; `inspect_model` gives the last error of one not working yet):
   `generate`, and put audio on an audio track with `add_clip`. Any later change to a working model asks the user
   again; until they allow and it works, the working version stays in use.

**A model for one of OVS's tools.** OVS comes with no models: a tool that needs one shows "Needs model" until the user's
agent brings one in. Such a tool asks for a job by its name (a capability) and takes whichever installed model has it, the
one installed last (`remove-object`, `cut-out`, `upscale-video` and `frames-between`: the user's pick, then OVS's own recipe where it has one, then the one installed last). So any model will do that keeps the job's contract, and the user can change it later. **Look in OVS's own
collection first** (`find_models({capability})` lists it before Hugging Face): what is there was written by OVS's
makers for this contract. Only when it has none for this PC, or the user wants another, bring one in yourself. The way in is
`write_model` as above, with the job's name in `capabilities`; OVS then does the try itself, with its own picture or sound, and
checks what comes back, there and in every later run (`example` can be `{}`).

*`track-points`: Follow object (`track_object`).*
- **It gets** `inputs["video"]["path"]`: a video without loss (FFV1 in .mkv) with exactly the frames to go through, its longer
  side 768 pixels at most; `inputs["points"]`: JSON text `[[x, y], ...]`, up to about 64 places in that video's pixels, all on
  the thing to follow; and `inputs["atFrame"]`: the frame they were read on, counted from 0. That is seldom the first
  one: follow from there to the end and also back to the start (run the frames in reverse when the model only goes forward).
- **It gives back** `{"kind": "points", "files": ["points.json"]}`; in that file `{"points": [[[x, y, seen], ...], ...]}`: for every
  frame of the video, every point in the order it was given, in the video's pixels, `seen` true or false (or 0 to 1). A point
  that is hidden or out of the picture stays in the list with `seen` false. On `atFrame` each point lies where it was given.
  OVS works out the way, the size and the turn from the points itself, and drops those that went astray.
- **The recipe:** `kind` and `output` `"points"`, inputs `{id: "video", type: "asset", accepts: ["video"]}`, `{id: "points", type:
  "text"}` and `{id: "atFrame", type: "integer"}`, all three required. Everything else has a default.
- **What to look for:** a tracker of any points through a long video that says when one is hidden (not one that finds poses,
  or a flow between two frames only); a licence the user can work with (say so when it is not for commercial use); weights in
  `safetensors`, as a pickle (`.pt`, `.pth`, `.ckpt`) can run code when it is loaded: then `torch.load(..., weights_only=True)` and
  compare the file's SHA-256 with the one its makers' page shows; enough memory for 768 pixels and some hundred frames on this PC
  (go through a long video in overlapping parts).
- **The try** is a card that goes over a wall for 32 frames, its places given on frame 12: they must end up within 4 pixels
  of where it went. Then follow something in one of the user's own clips and look at it before you say it is good.
- **Seen on 2026-12-23**, a hint of where to start and not OVS's choice; look for newer ones first: AllTracker, the user's
  own suggestion (code and weights MIT; the weights are a pickle, so `weights_only=True` and the SHA-256). CoTracker
  is not for commercial use.
- It needs a second model, for the outline of what was pointed at: any installed one with `segment` that takes `source`
  (a picture here), `box` and `points` as SAM 2.1's recipe does (`get_recipe("sam2-hiera-large")`) and gives a mask, white on black.

*`clean-sound`: Remove noise in the Sound tab.*
- **It gets** `inputs["audio"]["path"]`: a WAV of 48 000 Hz, two channels, 32-bit float, at most about a minute and a half of
  a recording at a time, with a second of the sound around the part that is kept; and `inputs["keep"]`: `"everyone"` or
  `"main voice"`.
- **It gives back** one sound file, 48 000 Hz with two channels, exactly as many samples
  long as it got, every sample in its place: OVS mixes it with the recording, so 1 ms late is refused as an echo. Models that
  work in another rate or with a delay: resample there and back, cut their delay off the start and pad the end. Do not make it
  louder or quieter, no fade, no limiter. A model with one channel
  runs on each side, or once when both sides are the same, and gives both.
- **The recipe:** `kind` and `output` `"audio"`, inputs `{id: "audio", type: "asset", accepts: ["audio"]}` and `{id: "keep", type:
  "choice", options: ["everyone", "main voice"], default: "everyone"}`; leave `"main voice"` out when the model cannot do it.
  Everything else it wants (a strength, a chunk length) has a default.
- **What to look for:** a licence the user can work with (say so when it is not for commercial use); weights in `safetensors`,
  as a pickle (`.pt`, `.pth`, `.ckpt`) can run code when it is loaded; 48 kHz, as a 16 kHz model takes the brightness out of
  the voice; made for speech in noise and not only for echo or music; the speed on this PC (the try's answer has
  `secondsPerMinuteOfSound`; the Sound tab shows the time from it); the language spoken. Listen for swallowed word ends and a
  watery voice in one of the user's own clips before you say it is good.
- **Seen on 2026-12-23**, a hint of where to start and not OVS's choice; look for newer ones first:
  Inworld Voice Isolator v1.5 (Apache-2.0, 48 kHz, 0.5 GB safetensors; other voices too, everyone or the main voice; one day old
  then, little proven); DPDFNet (Apache-2.0, 48 kHz, 10 to 15 MB, light on the processor; noise only, weights as ONNX or
  pickle); MossFormer2_SE_48K (Apache-2.0, 48 kHz, from 2024, pickle); DeepFilterNet 3 (MIT or Apache-2.0, 48 kHz, small and fast,
  older, needs its own compiled package). NVIDIA RE-USE is not for commercial use.

*`remove-object`: Remove object in the VFX tab (`remove_object`).* LaMa (`big-lama`) does it too, one frame at a time.
- **It gets** `inputs["video"]["path"]`: a video without loss (FFV1 in .mkv, 8-bit RGB, no sound) with exactly the frames to clean,
  and `inputs["mask"]["path"]`: one of the same size and count, gray, 255 where the object is and 0 elsewhere, already grown
  past its edge. The size is the clip's own, any width and height: scale or pad inside and give back what came. A picture
  is a video of one frame. A long clip comes in parts of 240 frames at most; the first frames of a later part are the ones
  cleaned before, with an empty mask: keep them as they are and go on from them, so nothing jumps where the parts meet.
- **It gives back** `{"kind": "video", "files": ["result.mkv"]}`: FFV1 .mkv, the same size, as many frames, in the same order, with the
  object gone. OVS takes only what is under the mask, with a soft edge; the rest stays the clip's own picture.
- **The recipe:** `kind` and `output` `"video"`, inputs `{id: "video", type: "asset", accepts: ["video"]}` and `{id: "mask", type:
  "asset", accepts: ["video"]}`, both required. A model that takes only so many frames at once adds `{id: "frames", type:
  "integer", max: 81}` (5 or more): OVS then sends no part longer than that. Everything else has a default. A model for
  single pictures goes through the frames in the adapter.
- **What to look for:** one made for removing or inpainting in *video*, so the filled place stays still over time; one that also
  takes the shadow away; a licence the user can work with (say so when it is not for commercial use); weights in `safetensors`,
  as a pickle can run code when it is loaded; the memory of this PC and the seconds per frame.
- **The try** is a card and a ball that go over a coloured wall for 30 frames, and one single picture: the wall must be back
  where they were, and nothing else may change. Then take something out of one of the user's own clips and look at several
  moments before you say it is good.
- It needs a second model that outlines the object: any installed one with `segment` (`list_models`).

*`cut-out`: Cut out person, and Subject on top and Replace background on a clip without a mask.* BiRefNet (`birefnet`) does it too.
- **It gets** `inputs["video"]["path"]` as above, no mask. In a long clip the parts share some frames, which OVS blends.
- **It gives back** a video as above, gray: white where people or the main subject are, black elsewhere, the steps between them
  for hair, motion blur and glass. No edge made hard, nothing cut out of the picture itself.
- **The recipe:** as above without `mask`.
- **What to look for:** a *matting* model for video without a first mask or a green screen; the rest as above.
- **The try** is the same picture. A mask that is black on the subject is refused; when nothing or everything was kept the answer
  has a `note`, as a model that knows only people finds none there: then try it on a clip with a person.

*`upscale-video`: Upscale in the Effects tab (`upscale_clip`).*
- **It gets** `inputs["video"]["path"]` as above, no mask, and `inputs["width"]` and `inputs["height"]`: the size wanted, even, in the
  video's own shape, 1.1 to 4 times as large. A model with a fixed factor, or one whose sides must divide by some number, scales
  and pads in the adapter and undoes it. Parts share some frames, which OVS blends.
- **It gives back** a video as above of exactly that size. Colour, light and place of everything stay as they were, only finer: a
  model that shifts colours is set right in the adapter, against the video it got.
- **The recipe:** inputs `video`, `{id: "width", type: "integer"}` and `{id: "height", type: "integer"}`, all required; `frames` as above.
  In `capabilities` it is `"upscale-video"`; `"upscale"` alone is a model for pictures from `generate`, which the button does not use.
- **An upscaler that is here already** (`list_models`: `"video-upscale"` or the like, made before this job had rules, such as SeedVR2) is
  not used by the button. Do not bring another one beside it when it suits this PC: write its connection anew for `upscale-video` by
  the lines above, with `write_model` under the same id. Its weights stay, so nothing is downloaded again, and the version that
  works stays in use until the new one does.
- **What to look for:** one made for video, so detail does not flicker from frame to frame; one that also takes compression away
  when the clips come from the web; the seconds per frame and memory at the size wanted; a licence and weights as above.
- **The try** is a card before a wall that was made small: made large and small again it must be the same picture, the wall must not
  flicker, one frame alone and an odd size must work too. Then upscale one of the user's own clips and compare a face, letters and
  thin lines with the original before you say it is good: models of this kind change small faces.

*`frames-between`: Smooth in the Speed tab (`set_speed` with `smooth: true`).*
- **It gets** `inputs["video"]["path"]` as above, 2 to 240 real frames of the file, and `inputs["between"]`: JSON text `[[a, t], ...]`: a picture
  between frame `a` and frame `a + 1` (from 0), `t` of the way (above 0, below 1). Some pairs have none, others many. OVS asks only
  where the file has no frame of its own, and never across a cut.
- **It gives back** a video as above of the same size with one frame for each entry, in the order given.
- **The recipe:** inputs `video` and `{id: "between", type: "text"}`, both required; `frames` as above (2 or more).
- **What to look for:** one that makes any moment `t`, not only the middle (else halve again until it is nearer than 1/32); hands and thin
  things that cross; the seconds per frame; a licence and weights as above.
- **The try** is a card that goes over a wall: in the frames made in between it must be where it was then, within 2 pixels. Then slow
  one of the user's own clips and look at the frames in between.
- **Seen on 2026-12-23**, a hint of where to start and not OVS's choice: RIFE 4.26 (code and weights MIT; the weights are a pickle, so
  `weights_only=True` and the SHA-256).

**Gated models (an account needed).** Some models (FLUX.1 [dev] and others) are gated: Hugging Face lets only a signed-in
user who accepted the model's terms download them. `find_models` shows `needsAccount`. `install_model`,
`install_hf_model` and `write_model` answer at once with `NeedsAccount`, `AcceptTerms` or `NoGatedAccess` (with
`url` and `settings` when there is one); a download Hugging Face refuses later fails its job, and `get_job` shows
`errorCode` (with `errorUrl` and `errorSettings`, each only when set):
- `NeedsAccount`: no Hugging Face account is connected, or (no url) its connection stopped working. Ask the user to
  open Settings › Accounts and press "Sign in with Hugging Face" (their default browser opens; "Use a token instead"
  is the fallback), and to accept the model's terms on its page (the url, when there is one). Then try again.
- `AcceptTerms`: the account is connected but has not accepted this model's terms. Ask the user to open the model's page
  (the url), read the terms and accept them with their account, then try again.
- `NoGatedAccess`: the connected token cannot download gated models. Ask the user to sign in again in Settings ›
  Accounts, or to make a token with "Read access to public gated repositories", then try again.
- Never ask for the token in chat and never put one in a recipe, adapter or message: the user connects in Settings only.
- Never get around a gate with a community re-upload of the same model; use the official repository or another model.
- A gated model that is already installed keeps working if the user disconnects; only new downloads need the account.
