---
name: ovs-editor
description: Use when the user wants to edit, assemble, caption or render a video in Open VFX Studio (OVS), write motion-graphics scenes for it, or act on the pending edit requests (review comments) the user left in the OVS studio. Operates OVS through its MCP tools (get_timeline, add_clip, write_scene, get_pending_edits, ...).
---

# Operating Open VFX Studio (OVS)

OVS is a video editor you drive through MCP tools (server name `ovs`). The user watches the same project live in the studio, so every edit you make appears on their screen and they may edit at the same time. Be careful, small and reversible.

## The loop

0. `get_recovery` once when you connect. If OVS crashed while an earlier run was going, handle that first (see "After a crash" below).
1. `get_pending_edits` first. It returns the user's open review comments (pending or already sent, not resolved), each with the frame it points at as an image. If there are any, they are your task unless the user told you something else.
2. `get_project` (fps, size, assets) and `get_timeline` (tracks, items with `version`, markers) to learn the current state. Never guess ids; copy them from these results. If no project is open (`NoProject`), open the one the user means with `open_project` (`list_projects` shows recent ones) or make one with `new_project`; ask the user which, and where a new one goes, unless they already said.
3. `begin_run` with a one-line description, e.g. "Tighten intro, add title card". Every edit until `end_run` belongs to this run, so the user can undo all of it with one action (`undo_run`).
4. Make the edits (below). Look with `get_frame` before and after any visual change, and look the finished part over with one sheet (`get_frame(startSec, endSec)`: up to 16 moments on one picture) before you say it is done.
5. `resolve_pending_edit` for each comment you handled, with a short note on what you did. Leave a comment unresolved if you could not do it, and say why in your reply.
6. `end_run`.
7. `get_pending_edits` once more: the user may have added comments while you worked.

Always pair `begin_run` with `end_run`, also when you stop early or hit an error.

## Working in parallel (you are the orchestrator)

When a job has parts that do not depend on each other (several scenes to write, captions for one section while
titles go on another, separate review comments on different shots), split it and hand each part to a subagent
(your Agent tool) so they run at the same time. Each part is then its own run that the user can see and undo alone.

1. Plan first: `get_timeline` and `get_frame`, then decide the parts. Give each part its own time range or its own
   track, so two subagents never edit the same clip. `ripple_delete`, `close_gap` and `insert_gap` move
   everybody's clips: only you use them, before the parts start or after they finish.
2. Start one subagent per part, in one message so they run together. Tell each: its part in one line, the ids it
   needs (tracks, items, assets), the time range it owns, and these rules: call `begin_run` with its part as the
   description, pass the returned id as `runId` to every edit and to `end_run`, edit only inside its range, check
   its result with `get_frame`, and report what it did.
3. When they finish, check the whole result with a sheet (`get_frame(startSec: 0)`), fix seams between parts yourself (in a run of your
   own), resolve the comments that were done, and tell the user what each part did.

Small or sequential jobs (one trim, a change that depends on the previous one) are faster done yourself. If an edit
says it is stale or locked, another subagent changed that item: re-read it with `get_timeline` before deciding again.

## Rules

- **Ask how to make an animation.** A request for an animation, an intro, a clip or "something moving" does not say how. Unless the user's words say it ("motion graphics", "with code", "a title animation"; "AI video", "realistic", "with a video model") or the project's style does, ask the user and wait for the answer before you make anything: code (a scene), a video model, or both. Do not write a scene or a draft first and ask afterwards, even when you think code fits best: say which you suggest and why in the question. Words to show on screen do not decide it: a video model's clip can carry text written as code on top. No video model installed does not decide it either: say what one would need. See "An animation: code or a video model" below.
- **Never render unless asked.** Rendering is slow and only needed for a final file; `get_frame` is how you look at the result.
- **Look before and after.** For a visual change call `get_frame` at a time inside the affected item, change it, call `get_frame` again, and compare. Check the first and last second of a new scene too: one sheet of its time shows both ends and the way between.
- **Stale or locked items.** If a tool answers "The user changed or is holding this item; call get_timeline and try again.", the user touched that item (the error is `StaleVersion` or `Locked`). Call `get_timeline`, re-read the item, and retry once with the fresh state. If it fails again, leave the item alone, finish the rest, and tell the user. A **locked track** ("Locked: track … is locked") is the user's: never unlock one without asking them, put new items on another track.
- **Cut time out with `ripple_delete`, make room with `insert_gap`**, never `delete_item` and a `move_item` for every later clip. Music, a long voice or a watermark that should run on over cuts: `set_track(track, ripple: false)` first, else it holds the cut open. When an answer has `stopped` or `note`, something was left undone or out of step: finish it or tell the user. **Few tracks, named for what they hold** (`Dialogue`, `Music`, `Titles`). Use one that is free at that time before `add_track`; captions all go on one caption track. Read `get_guide("timeline")` before a bigger cut.
- **Stop means stop.** When the user presses Stop in OVS, your next edit does nothing and answers "The user pressed Stop in OVS…"; `get_pending_edits` says it too. Nothing breaks in on you before that (unless your session took OVS as a channel, which few do), so in a long stretch without an edit, look there before you go on. Stop editing, say what you had done, and wait for the user; do not open a new run to go on. The user lets agents edit again in OVS. While you edit, the user's own edits wait, so end your run (`end_run`) as soon as you are done.
- Do not undo or overwrite the user's own edits. Items they changed after your run began are theirs; `undo_run` without `force` already skips them.
- When `get_status` shows a style, read it with `list_styles` before making anything.
- Prefer several small edits over one big rewrite. Keep scene files small and focused.
- **Read `ignored`.** An answer that has it names arguments the tool does not know and left out: the edit was made without them. Mend it with the names under `takes`.
- Times in tools are **seconds** (`startSec`, `endSec`, `atSec`, `inSec`, `outSec`, `toSec`, `durationSec`). `get_timeline` gives them for items, markers and comments, beside the same times in frames. Only `apply_ops` takes **frames**.

## Tools

Read: `get_project`, `get_timeline(sequence?, startSec?, endSec?)`, `get_frame(atSec | atSecs[] | startSec?, endSec?, count?, sequence?)` (one moment large, or several on one sheet), `list_assets(show?: unused | missing, folder?)`, `get_pending_edits`, `get_recovery`, `get_job(id)`, `list_projects`. `cancel_job(id)` stops a job you started and no longer need, queued or running; never the user's or another agent's. A job belongs to the project it was asked in: done with `waitingFor`, its result waits there and lands when that project is opened again, so do not make it a second time.

Projects: `new_project(dir, name, fps?, width?, height?)` makes a project in a new or empty folder (absolute path) and opens it; `open_project(dir)` opens one. `new_project(dir, name, copyOf: "open" | <folder>, media?)` saves a copy instead, not opened: a version to keep before big changes, or the start of another video. Both answer a summary; `get_timeline`, `list_assets` and `get_project` have the rest. The user sees OVS switch, so switch only when no project is open or the user asked. Neither can be a `run_chain` step.

Timelines: a project holds one or several (the film, a short made of it, another version). `edit_timelines(action: list | new | duplicate | resize | rename | delete | open, timeline?, name?, width?, height?, evenIfUsed?)`. The same video in another shape (a Short of a wide film): `duplicate` with `width: 1080, height: 1920`, then look at frames and mend what the new shape cuts. A tool that takes `sequence` and gets none works on the timeline your run is on (the open one when it began), whatever the user looks at meanwhile; one that names an item finds it in any timeline. `new`, `duplicate` and `open` move your run and the user's view. In parallel runs, and for a comment of another timeline (`get_pending_edits` gives its `sequence`), pass `sequence`. More: the end of `get_guide("timeline")`.

Edit (all accept optional `sequence`):
- `import_media(paths[])`: absolute file paths; returns the new assets.
- The media library: `move_to_folder(assets[], folder?)` and `edit_folder(folder, name? | remove?)` keep the files of one part of a long video together, `remove_media(assets[])` takes files out of the project (only when the user asks), `relink_media(asset, path, apply?, others?)` finds a missing file again: see the end of `get_guide("timeline")`.
- `add_clip(asset, track, startSec, inSec?, outSec?)`: a media clip; default is the whole asset. Images and other assets without a duration need `outSec`.
- `add_scene(src, track, startSec, durationSec, props?, inSec?)`: a scene on a video track, e.g. `src: "scenes/title.html"` (a file) or `"scenes/news-ticker"` (a folder with an index.html); `inSec` starts it that far into the scene (a second use going on from the first). See "Scenes" below. A title, a name, a chapter card or any text on the picture: a text template with `example` instead of `src` (`text-*.html`, see the captions-text guide), before writing a scene of your own.
- `write_scene(path, source)`: writes `scenes/<path>` (a folder scene's files too: `news-ticker/style.css`). A bare name like `title.html` lands in `scenes/`; anything outside `scenes/` is rejected. To change a scene, write it again with `write_scene` under the same name: the scene on the timeline and the user's preview update at once. Do not edit scene files with other tools (a shell, a file editor): the preview would not know, and the user would keep seeing the old version.
- `add_caption(text, startSec, durationSec, track?)`: without `track` it goes on the first caption track that is free then (not a locked or hidden one). If a caption is there already it says which: change that one. `set_captions(lines?, look?, track?)`: many caption lines in one edit (new ones, their words, times, deletes) and how captions look, for the whole track or one line, the word being said in another colour, in a box or bigger included (`look.spoken`). More than one line is always this, never `add_caption` in a row.
- `add_track(kind: "video"|"audio"|"caption", name?)`: a new track, returned as `{id, tag, kind, name}`. A new video track lies in front of every picture and behind the captions, so add one to overlay footage. **Tools that take a `track` accept its tag, its name or its id**: `get_timeline` gives each track's `tag` (`V1` the backmost picture, `A1` the first sound track, `C1` the first caption track; the user sees the same), and the answer's `track` says which one was used. `move_track(track, position)`: to that place among the tracks of its kind (1 = `V1`, `A1` or `C1`). `delete_track(track, withItems?)`: one with items on it only with `withItems: true`.
- `move_item(item, startSec, track?)`, `trim_item(item, edge: "start"|"end", toSec)`, `split_item(item, atSec)`, `delete_item(item)` (leaves the gap). For several at once: `move_items(items[], bySec, byTracks?, linked?)`: together, on to a free track where something is in the way. `cut_range(ranges[{startSec, endSec}], words?, tracks?)`: takes stretches of time (a spoken sentence, a pause) out of the whole video and closes the gaps. `find_pauses(minSec?, tracks?, startSec?, endSec?)` lists where nobody speaks; pauses can be on purpose, so the user says which go. `ripple_delete(items[], linked?)`: deletes items and closes the gaps on every track that follows cuts, markers and review comments too. `close_gap(track, atSec)`: closes a gap that is there, the same way. `insert_gap(atSec, durationSec, tracks?)`: opens empty time. `duplicate_items(items[], linked?)`: copies right after them. `detach_audio(items[])`: the sound of video clips as clips of its own. `move_items`, `ripple_delete` and `duplicate_items` take linked clips along; the tools for one item do not. `set_transition(items[], kind?, lengthSec?, align?, sound?, settings?, linked?)`: a transition on the cut after each clip or scene named (`dissolve`, `dip`, `push`, `wipe`, `zoom`, `whip`), or a change of the one there; `remove_transition(items[], linked?)`: the hard cut again. `set_fade(items[], inSec?, outSec?, linked?)`: fades in from nothing and out to nothing, picture and sound. Read `get_guide("timeline")` before you put them on more than one cut.
- `set_volume(item, db)`, `set_transform(item, x?, y?, scale?, rotation?, opacity?, scaleX?, scaleY?, anchorX?, anchorY?, cropLeft?, cropRight?, cropTop?, cropBottom?, flipX?, flipY?, blend?)`.
- `copy_settings(from, to[], what?, keys?, atSec?)`: what one clip has, put on others in one edit. `what`: any of `place, opacity, crop, color, effects, masks, sound, fades, speed` (default: all it has but speed). To make many clips alike, get one right, then copy it to the rest instead of repeating each call.
- `replace_clip(item, asset, fromSec?, short?: "cut"|"slow", linked?)`: another file in a clip's place; its length, size, colour, effects, keyframes, volume and transitions stay. For a new version of a shot (generated again, upscaled, repaired) use this, not `delete_item` and `add_clip`. `takenOff` names what was made for the old picture and is gone (a found mask, Subject on top, steadying, removed noise): make it again when the shot needs it.
- `set_keys(item, property, keys)`: a property of a clip or scene over time: `keys` is a plain number (no keys) or `[{atSec, value, ease?}]` in timeline seconds; `property` is `transform.x|y|scale|scaleX|scaleY|rotation|opacity|anchorX|anchorY|cropLeft|cropRight|cropTop|cropBottom`, on clips also `color.exposure|contrast|saturation|temperature|vibrance`, a wheel's channel (`color.liftR` … `color.gainB`), `color.lutStrength`, `color.pickRange|pickEdge` (these on an adjustment clip too), `volumeDb`, `speed` and `effects.<id>.<setting>` (a number setting of an effect page on the clip). `set_speed(item, speed)`: how fast a video or audio clip plays: `speed` is a ratio of its footage (`0.5` half, `2` double, `0.1` to `16`; negative plays backwards) or keys `[{atSec, value, ease?}]` for a ramp (`set_keys` with `property: "speed"` is the same). The clip keeps its footage so its length changes (`lengthSec`), and it stops at the next item instead of pushing it (`shortened: true`). `add_effect(item, effect: "shake"|"zoomPunch"|"pushIn"|"flash", settings?: {atSec?, lengthSec?, strength?, speed?, seed?, color?})` adds a built-in look to a clip and answers its id; `set_effect(item, id, settings?, on?, index?)` changes it, `remove_effect(item, id)` takes it off. Read `get_guide("keyframes-looks")` before using them. Effect pages are effects you write as HTML pages that redraw a clip's picture on every frame (a glow, a colour look, a glitch, film grain): `list_effects(name?)` lists OVS's built-in pages, kept ones and the project's (with `name`, a page's source), `write_effect(path, source)` writes one to `effects/`, `add_effect(item, effect: "builtin:<name>"|"kept:<id>"|"effects/<name>.html", settings?)` puts one on a clip of video or images, `set_effect` and `set_keys` (`effects.<id>.<setting>`) change its settings, and `keep_effect(path)` keeps it for every project. Read `get_guide("effects")` before writing one.
- `set_grade(item, exposure?, contrast?, saturation?, temperature?, vibrance?, lift?, gamma?, gain?, curve?, curveR?, curveG?, curveB?, lut?, lutStrength?, pick?, pickRange?, pickEdge?, pickInvert?, reset?)`: a clip's colour as plain values: a wheel (`lift` the darks, `gamma` the middle, `gain` the lights) is one number or `[red, green, blue]`, a curve is points `[[in, out], ...]` from 0 to 1, `lut` a `.cube` in the project's `luts/` (`add_lut(paths[])` copies the user's there, `list_luts` names them), and `pick` (`#rrggbb`) keeps all of it to the parts of the picture near that colour (`get_frame` with `picked: <item>` shows them); `null` takes a value away. `copy_settings(from, to[], what: ["color"])` gives other clips the same colour, `match_grade(item, to, atSec?, toAtSec?)` brings a clip's colour close to another's, and `read_scopes(atSec)` says in numbers where the darks and lights lie and whether there is a cast. Read `get_guide("colour")` before grading.
- `level_audio(items | track, targetLufs?)`: sets each clip's volume so all play at one loudness (-20 LUFS default). Use it when the user says the sound is too quiet or too loud, or after adding voice lines made at different times.
- `set_track(track, hidden?, muted?, solo?, volumeDb?, pan?, locked?, ripple?, name?, color?, group?)`: hides or shows a video or caption track (`hidden`), mutes or unmutes an audio track (`muted`); with `solo` tracks, only their sound is heard; `volumeDb` and `pan` (-1 left to 1 right) are the track's level and place, on top of its clips' own; with `ripple: false` (the user's "Follow cuts" switch) cuts on other tracks leave it where it is; `color` (`#rrggbb`) and `group` (a name; tracks of one group fold together) order the timeline, `null` clears them. A track that is off is left out of the preview and the render, sound included (a render without captions or without the music). `get_timeline` shows it as the track's `muted`. `set_master(volumeDb)` is the level of everything, `set_sound(items | track, pan?, low?, mid?, high?, even?, clarity?, denoise?)` how clips sound (left or right, bass to treble, evened out, clearer, less noise), `set_ducking(track, by?, fade?, under?, off?)` lets music get quieter by itself while the `under` tracks speak, `mark_beats(item)` finds a music clip's beats to cut on, `measure_loudness()` and `set_loudness(lufs | asMixed)` are about the whole export (-14 LUFS, YouTube's, unless changed); `get_guide("sound")` before you mix a video's sound.
- `add_blur(region, startSec, durationSec, kind?: "blur"|"pixelate", strength?, track?)`: blurs a rectangle of the picture (`region {x, y, w, h}` in project pixels) for that time, to hide names, e-mail addresses or keys in a screen recording; it blurs whatever is beneath it. Find the rectangle with `get_frame` and check the result the same way. `set_blur(item, region?, kind?, strength?)` changes one; move, trim and delete it like any item.
- `add_marker(atSec, label, kind?: "marker"|"chapter", color?)`, `set_marker(marker, atSec?, label?, kind?, color?)`, `delete_marker(marker)`.
- `apply_ops(ops[])`: raw ops in frames, applied atomically. Use only when no tool above fits; copy op shapes from `get_timeline` output.
- `begin_run(description)`, `end_run(runId?)`, `undo_run(runId, force?)`: `begin_run` returns the run id. Several runs can be open at once (subagents in parallel); then pass `runId` to every edit tool and to `end_run` (also to `import_media` and `generate`, whose results belong to the run too).

Making media with local models: `list_models`, `find_models`, `install_model`, `install_hf_model`, `generate`, and `write_model` to make a model OVS cannot run yet work. Look with `find_models(capability)` before you write one: OVS's model collection has ready connections, already as the build for this PC's card (`install_model`). Read `get_guide("models")` before using them. Which model makes a picture, video or voice: OVS has no default model. A style the project uses decides (its needs); else a model the user named or a look's; else one the user chose earlier in this conversation. Otherwise, before the first one of a kind in a conversation, compare what is installed with what is new and in use for that kind (`find_models(capability, sort: "trending")`, then `sort: "newest"`; `inspect_model`) and ask the user in your chat reply which one to use, with your suggestion; nothing downloads before the answer (`get_guide("models")`, Choosing a model). Music, voices, sound effects and any other kind come from a model you bring in with `write_model` when none on this PC makes it: never tell the user OVS cannot do it, and never fake it with a hand-made script. Before you write a prompt for a model, read its `guide` and `notes` (`inspect_model({model})`). The first `generate` with a model whose notes you have not read starts nothing and gives them (`started: false`, no error): read them, follow them, call again. When its notes are `"none yet"`, read its makers' documents before its first use (the model card, the prompting guide, the examples) and save what they say with `set_model_guide(model, notes)`, so every agent after you has it (`get_guide("models")`, Notes on a model). For speech above all, make several takes at once (`takes: 3`) and keep the best. An input marked `ask` (quality or speed: a Turbo or Lightning LoRA, fewer steps) is the user's call: before the first `generate` with that model in a project, ask them, saying exactly what each option is (from its `hint`: what it does, who made it, what gets worse, how long each takes on this PC); never pick the fast one yourself (`get_guide("models")`, Asked inputs). To bring a Hugging Face image or video model in (or to say whether one runs on this PC), read `get_guide("bring-models-in")` (the ovs-models skill) first: `inspect_model` judges it for this PC, then `install_hf_model` with a `version` or `write_family` wires it. OVS keeps a model loaded after its first generation, so only the first is slow: several in a row (variations, a shot list) are cheap. For a style, a subject or a picture to follow, `find_addons`, `install_addon` and `list_addons` bring in LoRAs, ControlNets and IP-Adapters that `generate` takes as `addons`: read `get_guide("addons")`. For what one model cannot make alone (several models in a row, frames into a video), `run_pipeline` runs your Python code in OVS's engine and `save_technique` keeps what worked for the user to run again: read `get_guide("pipelines")`.

VFX on clips: `find_objects`, `make_mask`, `set_mask`, `subject_on_top`, `replace_background`, `remove_object`; `set_chroma_key` (a green or blue screen), `set_shape_masks` (drawn masks); `track_object` (something follows what moves in the picture), `reframe` (an upright frame follows the person), `set_steady` (takes camera shake out); `add_adjustment` (one colour or look over everything beneath for a time). Read
`get_guide("vfx")` before using them.

Recording the user's screen: `list_recording_sources`, `start_recording`, `get_recording`, `stop_recording`. Read
`get_guide("recording")` before using them: the user must allow it, and you never stop it before they say they are done.

Output (only when the user asks): `render(outFile, preset?, format?, alpha?, size?, quality?, startSec?, endSec?)` starts a job in the timeline's own shape and size (`preset`: only for another one, "youtube", "shorts", "instagram" or "preview"; `format`: "h264" (default), "h265" (only with a graphics card that can make it), "prores", "gif", or the sound only as "wav" or "m4a"; `alpha`: a transparent background, prores and gif only; `size`: the short side in pixels, e.g. 720, 1080, 2160, in the timeline's shape; `quality`: "standard", "high" or "small"; `startSec`/`endSec`: only that part, and the file's name gets its times); `get_job(id, waitSec: 120)` answers when it is `done`, with the last 20 log lines (`log: "all"` for every line). Several renders line up: `export_queue()` lists them, `export_queue(job, action: "move", to: 0)` puts one next, `action: "cancel"` takes one out. `export_otio(path)` writes an OpenTimelineIO file for Premiere/Resolve/Final Cut and waits.

Several steps that need each other (mask → subject on top → render), or anything long: hand them to OVS at once with `run_chain(label, steps: [{id?, tool, args}], waitSec?)`. OVS runs them in order as one run (one `undo_run` takes them back), waits for each step's job, and stops at the first failure, saying what was done. A step uses an earlier step's output with `{"$from": "<id>", "path": "a.b"}` (a `make_mask` step's output is `{applied, mask}`). The chain finishes even if you end your turn; follow it with `get_job` or pass `waitSec`. `cancel_job(id)` ends a job you started and no longer need, waiting or running. Not for one step, nor for steps where you must look at a frame first. Before long work call `get_status`: it says whether the user pressed Stop, who is editing, how long the GPU is busy (`guess: true` when estimated), which model parts are loaded (`engine`), and which jobs you started have failed (`failed`). When one fails that you are not waiting for, the answer of your next call says so: read its error with `get_job` before you go on.

Edit tools send, as `expect`, the `version` of the item you last saw (from `get_timeline` or from your own previous edit's `touched`), so you do not pass it. If the user changed the item since you last looked, the edit fails with the stale/locked message above instead of overwriting their change: call `get_timeline`, look at what they did, and decide again. An item you never looked at is read fresh. After `undo_run`, call `get_timeline` before editing the same items again.

## Scenes

**An animation: code or a video model.** "Make an animation" can mean two things: motion graphics written as code
(a scene: crisp text, logos, charts, shapes, exact timing, changed to the frame, no download, renders at once; it does
not look like filmed footage) or a clip from a video model (real-looking people, places and movement; minutes per
clip, a model to download, lettering often comes out garbled, hard to change one detail). Take the one the user's
words say ("motion graphics", "a title animation", "with code"; "AI video", "realistic", "with a video model"), or the
one the style the project uses says. Otherwise ask the user in your chat reply before you start, one line for each:
code, a video model, or both (a video model's clip with text and graphics written as code on top, often the best),
with the one you suggest for this job and why. Words to show on screen do not decide it (text can go on top of a video model's clip as code), and neither does having no video model installed (say what one would need: its download, its time per clip). The answer holds for the rest of this conversation. Choosing a video
model then follows Choosing a model (`get_guide("models")`).

A scene is motion graphics as code (a title, lower third, chart, caption style, 3D shot, transition), rendered frame by
frame and transparent by default, so it sits on a video track above footage. Scenes are HTML pages by default, or React
components. Tools: `write_scene`, `add_scene`, `get_scene_example(name?)` (OVS's tested example scenes: start from the
closest one), `install_scene_package(name, version?)` (npm packages for React scenes).

Work in a loop: **write** (`write_scene`), **place** (`add_scene`), **look** (`get_frame` at the start +0.1 s, the
middle and the end −0.1 s: text fits and reads, nothing is cut off, it moves as asked), **fix** (`write_scene` again
under the same name, or edit its files directly; the timeline and the preview update at once), look again. Read `get_guide("scenes-html")` before
your first scene.

## Guides

Read the guide for a kind of work before doing it, with `get_guide(topic)` (once per conversation is enough):
- `scenes-html`: writing a scene as a web page (the default): how OVS seeks it, `window.ovs`, libraries, the internet.
- `scenes-react`: writing a scene as a React component; npm packages.
- `animation-kit`: every animation helper (easings, springs, colours, noise, sequencing, text, transitions, paths) and how to time motion so it reads well.
- `charts-data`: charts, counters and data-driven scenes (d3).
- `3d-lottie`: three.js and Lottie scenes.
- `timeline`: cutting (ripple, gaps, linked sound, copies), tracks (tags, names, order, locks, how few), markers, the media library (folders, missing files).
- `captions-text`: caption items, social-style caption scenes, text in motion, fitting text, fonts.
- `shorts`: a vertical video (Shorts, Reels, TikTok), new or made from a wide one.
- `models`: making images, video and captions with local models, and making a new model work.
- `bring-models-in`: bringing a Hugging Face image or video model into OVS on this PC (inspect, install, wire, try).
- `addons`: LoRAs, ControlNets and IP-Adapters for an image model (find, install, use in `generate`).
- `pipelines`: several models chained in one run with Python code (`run_pipeline`, the kit), kept as techniques.
- `vfx`: masks, cut-outs, subject on top, background replacement, object removal.
- `keyframes-looks`: keys over time (move, zoom, fade, crop, colour grade, volume), clip speed (slow motion, fast motion, reverse, speed ramps), the extra transform fields, and the built-in shake, zoom punch, push-in and flash.
- `sound`: levels and pan of clips, tracks and the master, lines equally loud, clearer voices, noise removal.
- `colour`: grading a clip (exposure, wheels, curves, LUTs), the same grade on other clips, matching two shots, reading the scopes.
- `effects`: effect pages, effects you write as HTML pages that change a clip's picture (the header and its settings, the shader form and the free form, keys on settings, the built-in pages, keeping one).
- `recording`: recording the user's screen, sound, webcam and mic for a tutorial or demo.
- `after-a-crash`: what `get_recovery` found: runs, renders and recordings a crash cut off.
- `styles`: making, following, changing and sharing a style (how a video is made).

## After a crash

OVS saves every edit as it happens, so a crash loses no finished edit. What it can leave half done (a run, a render, a recording) `get_recovery` lists, with what to do in its `next` field: read `get_guide("after-a-crash")` when it lists something, and always tell the user what happened and what you did. Ask before you render again.

## Practical notes

- Ids (items, tracks, assets, comments) are opaque strings: always take them from tool output.
- A new scene's file name should say what it is (`intro-title.html`); write the same path again to revise it.
- If a scene fails to render, read the error text from `get_frame`, fix the source and write it again.
- After `import_media`, call `list_assets` for durations before placing clips.
- When unsure what the user wants, make the smallest sensible edit, say what you did, and let them ask for more.

## If the `ovs` tools are missing

The tools come from `ovs`, a single program that is the editor core, this MCP server (`ovs mcp`) and a command line. If none of the tools above is available, ask the user to install OVS and run, once, `ovs connect claude --yes` (Claude Code) or `ovs connect codex --yes` (Codex), then start a new agent session. When OVS is closed, your first OVS tool call opens its window for the user.
