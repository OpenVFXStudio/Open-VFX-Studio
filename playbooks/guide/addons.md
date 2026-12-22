<!-- ovs-guide: {"title":"Add-ons: LoRA, ControlNet, IP-Adapter","about":"Finding, installing and using LoRAs, ControlNets and IP-Adapters with an image model (find_addons, install_addon, list_addons, generate's addons): which models take which, strengths, control maps, licences, adult content."} -->
# Add-ons: LoRA, ControlNet, IP-Adapter

Use this when the user wants a style, a character or a subject a model does not know (a LoRA), wants a picture to
follow the shape of another (a ControlNet) or to look like a reference picture (an IP-Adapter). They work with an
installed model that takes them (images, and LoRAs on Wan video); `generate` takes them as `addons`.

## What each model takes

| Model family | LoRA | ControlNet | IP-Adapter |
| --- | --- | --- | --- |
| SDXL, SD 1.5 | yes | yes | yes |
| Flux | yes | yes | no |
| Qwen-Image | yes | yes | no |
| Z-Image Turbo | yes | no | no |
| Wan (video) | yes | no | no |

`inspect_model({model})` gives a model's `addons` (the kinds it takes and the base models an add-on must have been made for).
An add-on made for another base (an SD 1.5 LoRA on SDXL) does not work: OVS refuses it, and `list_addons(family)` and
`find_addons` only show what fits. A model the user's agent made (`write_family`) takes **no** add-ons: its own code
does not apply them, so OVS refuses them for it. A ControlNet of a kind the model has no pipeline for (a Flux
ControlNet on SDXL) is refused before it downloads. IP-Adapters come only from OVS's verified list (today one for
SDXL): IP-Adapter files from another Hugging Face repository are refused.

## The steps

1. **Find.** `find_addons(family, kind?, q?)` answers `{cards, hfFailed}`: OVS's **verified** add-ons first, then
   Hugging Face ones. Prefer a verified one: OVS has checked its files and licence. Each card has the `label` (the
   licence in plain words), `licence`, `bytes` (what an install downloads), `adult`, `gated`, `installed`, `trigger`,
   `page` and, when it cannot be installed, `why`. `hfFailed: true` means Hugging Face could not be read just now
   (all of it, or some searches): the verified cards are there, some Hugging Face results may be missing; try again
   later for them. Show the user two or three
   candidates with their licence label and size.
2. **Say the licence.** Tell the user the label before they decide: "commercial use is fine", "non-commercial only",
   "attribution needed" or "OVS cannot read this licence: read it on the page". Anything non-commercial or unclear
   will be listed again in the render's licence notes.
3. **Install.** `install_addon(family, verified)` for a verified id, or `install_addon(family, repo, file?)` for a
   Hugging Face one (`file` when the card lists several `choices`). A verified add-on that is neither gated nor adult
   installs at once. Anything else makes OVS ask the user in the studio: you get `waitingForUser`; tell them what you
   asked for and why, then wait and check `list_addons` later. Never ask for a Hugging Face token. A gated
   repository sends the user to its page first (NeedsAccount, AcceptTerms), as for models.
4. **Look.** `list_addons(family?)` answers `{addons}`: id, name, kind, `base`, `label`, `installed`, `trigger` (words
   that call a style up: put them in the prompt) and, for a union ControlNet, `modes`.
5. **Generate.** `generate(model, inputs, addons: [{id, strength?, image?, mode?, start?, end?}])`.

## Using them in generate

| Kind | Needs | strength | Also |
| --- | --- | --- | --- |
| LoRA | `id` | 0 to 2, default 1.0 | up to 5 LoRAs in one run |
| ControlNet | `id`, `image`, and `mode` for a union one | 0 to 2, default 0.8 | `start` and `end` (0 to 1, default 0 and 1, `start` < `end`): the part of the steps it acts on |
| IP-Adapter | `id`, `image` | 0 to 1, default 0.6 | one per run |

- **One ControlNet and one IP-Adapter per run**, up to five LoRAs, each add-on once. A misspelt key is refused.
- **A ControlNet's `image` is the control map** (an edge drawing, a depth map, a pose picture), fitted to the
  run's size with its aspect kept (letterboxed with black bars; a normal map with the flat normal). Make the map
  from a photo or a clip frame with `make_control_map` (see Guides and control maps below). `image` is an
  image asset id (`list_assets`; `import_media` first for a file).
- **A union ControlNet needs `mode`**, one of the add-on's `modes` (from `list_addons`). Others take no `mode`.
- An IP-Adapter's `image` is the reference picture; keep its strength at 0.6 or lower unless the user wants it to
  copy the reference closely.
- **Strengths.** Start at the default; for a LoRA that overpowers the picture go down in steps of 0.2; above 1.2 it
  usually breaks the picture. Change one thing between tries and look at the result (`get_frame` or the asset).
- The add-ons' sizes count in the run's GPU need. A refusal says why (not installed, blocked, not for this model, a
  kind it does not take, a ControlNet it cannot pair with, too many of a kind, the same one twice, a model your agent
  made, adult add-ons off); fix it and try again.
- The first run with a LoRA may install `peft` into the model's environment once (a LoRA the user added from a file
  to a model installed before add-ons); that run takes a little longer.

## Guides and control maps

A guide tells a model what shape to follow. OVS makes the control map for you; the map is an image asset (role
`control`, shown in Media and kept with the picture it came from). The user's Guides (in the Generate tab) use the
same maps: a map you make is in their Control map list, and a map they made or edited is what `get_control_map`
shows you.

### The shortest path that works

1. **Choose the kind** by what must stay from the picture: `pose` (a person's stance), `depth` (the scene's shapes and
   distances), `edges` (outlines, canny), `softedge` (looser outlines), `normal` (surface directions), or `reference`
   (no map: the picture an IP-Adapter takes, so the result looks like it). Only one ControlNet guide and one
   reference per run: pick the guide that matters most.
2. **Make the map:** `make_control_map({from, kind})`. `from` is `{asset}` (an image asset) or `{item, atSec}` (a
   clip's own source frame at that timeline time, not the composited one). For a pose the detector is `vitpose`
   unless the user needs hands or face (`dwpose`, see below); depth and normal use Depth Anything V2 Small; edges and
   soft edges need no model. It answers `{id, kind, state, next}`, a job: wait with `get_job({id, waitSec: 60})`;
   the job's result `asset` is the map (for `reference`, the picture). In `run_chain` the chain waits for it, and a
   later step takes the map as `{"$from": <its step id>, "path": "asset"}` (into `set_pose`'s `asset` or a
   `generate` add-on's `image`).
3. **Look at it, with the model you will use:** `get_control_map({asset, model})` gives the picture, the kind, where
   it came from (`from`), whether a pose was `edited` by hand, and `generate`: the exact entry to put in generate's
   `addons` (`{id, image, mode?, strength, start, end}`), or `generate: null` and `why` there is none and what to
   install (`install_addon({"family": …, "verified": …})`, spelled out).
4. **Fix a pose if it is wrong:** the joints are shown by name (OpenPose-18: `nose`, `neck`, `right_shoulder`,
   `right_elbow`, `right_wrist`, `left_shoulder`, `left_elbow`, `left_wrist`, `right_hip`, `right_knee`,
   `right_ankle`, `left_hip`, `left_knee`, `left_ankle`, `right_eye`, `left_eye`, `right_ear`, `left_ear`), each
   `[x, y]` from 0 to 1 of the picture from its top left (y grows downwards), or `null` when out of sight. Right and
   left are the person's own: facing the camera, their right wrist is on the picture's left. Send only what moves:
   `set_pose({asset, pose: {people: [{joints: {right_wrist: [0.3, 0.2]}}]}})` raises person 1's right wrist and
   leaves everyone else as they are. `people[i]` is the map's person i: joints you leave out stay, a joint set to
   `null` is taken away; `{}` keeps a person as is (to reach person 2: `[{}, {joints: …}]`); `null` (or
   `{"remove": true}`) takes that person away; people after the end of your list stay; an entry past the last
   person adds one. Each person keeps their own hands and face; no size is needed. Wait with `get_job`, then look
   again. One undo brings the old map back.
5. **Generate** with that entry: `generate(model, inputs, addons: [<the generate entry>])`. A reference goes to an
   IP-Adapter instead: `{id: <IP-Adapter from list_addons>, image: <reference asset>, strength: 0.6}`.

### Strength

Give a **pose** guide `strength: 1.2`; other guides start at 0.8 (the ControlNet default). A pose map is thin lines on
black, so at 0.8 a union ControlNet (xinsir's, in `openpose` mode) keeps the stance and place but not a moved arm or
leg; at 1.2 to 1.5 it follows the edited joints. Depth and edge maps cover the picture and are followed closely at 0.8.
When a pose edit is not followed, go up in steps of 0.2 to 1.5, no higher.

### Detectors and licences

`vitpose` (the default) is Apache-2.0: commercial work is fine, body only. `dwpose` (DWPose) adds hands and face but is
**non-commercial** (its training data is): use it only when the user needs hands or face, and tell them the result is
then marked non-commercial. Maps OVS draws itself (edges, soft edges, a pose drawn from joints) carry no licence of
their own.

### When it answers with an error

| It says | It means | Do |
| --- | --- | --- |
| `… is not installed yet … install_model <id>` | The detector for that kind is not on this PC | `install_model <id>` (`vitpose`, `dwpose` or `depth-anything-v2-small`), wait for it, then make the map again |
| `kind is pose, depth, …` / `… does not make … maps` / `settings.<k> …` | An unknown kind, a detector of another kind, or a setting that kind does not take | Use one the message lists (edges: `low`, `high` 0–255; softedge: `strength` 0–1; dwpose: `hands`, `face`) |
| `… is not a picture` | `from.asset` is a video or a sound | Give an image asset, or `{item, atSec}` for a clip's frame |
| `… is not a control map` | `get_control_map` / `set_pose` got another asset | Use the job result's `asset` |
| `only a pose map takes joints` | `set_pose` on a depth, edges, … map | Make it again with other settings (`make_control_map`) |
| `… is not a joint` / `… from 0 to 1 …` | A misspelt joint name, or a point off the picture | Use the names above; keep x and y in 0–1 |
| `Busy` (`… is being made again already`) | Another edit of that map is running (the user's or yours) | `get_job` the running one, then send yours again |
| A job failed: `… changed while it was being made again` | The user or an undo changed the map meanwhile; your result was not applied | `get_control_map` again and redo your change on what is there now |
| `generate: null` with `why` | No installed ControlNet takes that kind for the model | Install the add-on `why` names (`install_addon`), or pick another kind |
| `… is editing this project` / `Stopped` | Another editor has control, or the user pressed Stop | Tell the user and wait for them; do not retry in a loop |

## Rules

- **Verified first.** Suggest Hugging Face ones only when no verified one fits.
- **Adult add-ons only if the user turned them on** (Settings). They are left out of `find_addons` and `list_addons`
  otherwise; never suggest turning it on, and never look for them yourself.
- **Only the user adds a file from their own disk or removes an add-on** (in the model library). You have no tool for
  it: tell them where to do it.
- What made a generated picture (the model and each add-on with its licence) stays with it, so a render's notes can name
  them even if the add-on is removed later.
