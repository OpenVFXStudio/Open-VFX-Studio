<!-- ovs-guide: {"title":"Cutting and tracks","about":"Shortening or opening up a cut (cut_range, ripple_delete, close_gap, insert_gap), moving several clips (move_items), linked picture and sound (detach_audio), copies, transitions and fades (set_transition, set_fade), and tracks: tags, names, order, locked tracks, tracks that stay put on cuts (music), how few tracks to use, captions on one track, markers, several timelines in one project."} -->
# Cutting and tracks

## Taking time out, making room

- **Take a sentence, a pause or a mistake out:** `cut_range(ranges: [{startSec, endSec}, …], words: true)`, with a caption line's times
  from `get_timeline`. `words` moves each edge to the quietest place within 0.15 s, so no word is bitten; leave it out when the user gave exact times. It cuts through every track that follows cuts, trims or splits what lies there and closes the gap, all as one undo. Give every stretch
  of the pass in one call, with the times as they are before it. The words of a caption that is only partly cut stay: change them with `apply_ops` (`setItem`, `patch: {text}`).
- **Pauses and ums:** `find_pauses` lists the pauses from the sound itself, with what is said before and after; `clips` looks only in
  some clips. `fillers: true` adds the ums, by the user's own list for the language spoken (or `fillerWords`). They need the words of the
  files: those under `unheard` have none yet, and `generate({model, inputs, wordsOf: "ums"})` with a speech model gets them: it
  listens for the ums too, which it leaves out of captions. Some can still be missed: `sounds` are places where somebody makes a sound
  and no word stands for it (an um, a breath, a laugh). It cuts nothing. Tell the user what there is and let them pick, or say that they can hear and tick each one themselves in Clip > Pauses and ums. Then all of the picked ones in one
  `cut_range` with `words: true` and `breathSec: 0.3`: a cut without a breath sounds chopped. Leave music out with `tracks`.
- **Take a part out:** `split_item` at both ends of the part (the clip, and its linked sound at the same times), then
  `ripple_delete(items)` with the middle pieces. Everything after it moves earlier by one amount on every track that
  follows cuts (all but locked ones and those with `ripple: false`), with the markers and review comments, so what was in step stays in step. Name all the pieces of a tightening pass in one
  call: it closes each gap, and it is one undo.
- **Hold a moment (freeze frame):** `split_item(item, atSec, holdSec: 2)` on a video clip. The picture stands still that long with
  the clip's place, crop, colour and effects; its sound pauses, and everything after it moves on as with `insert_gap`. The answer's
  `item` is the held picture, a clip like any other: put a title or an effect over it, or `trim_item` it longer or shorter. Its
  last moment is the frame the video goes on with, so the cut out of it does not show.
- **Take a frame as a picture:** `save_frame(atSec)` answers an `asset`. The last frame of a clip saved this way and given to `generate`
  as the first picture lets a video model go on where the clip ends; it also makes a thumbnail. Take it where nothing is over the
  picture (no caption or title), or that is in it too.
- **Close a gap that is there:** `close_gap(track, atSec)`, with any time in the gap. Everything after it moves earlier
  in the same way, as far as the other tracks have room: a title that runs into the gap holds back what follows it there.
- **Make room:** `insert_gap(atSec, durationSec)` moves everything that starts there or later. An item running through that
  moment stays whole; split it there first if it should open too. With `tracks` only those move, and markers stay.
- **Put a clip between others:** `add_clip(…, mode: "insert")` at that moment. Everything after it moves on by the clip's length on
  every track that follows cuts, and what plays through that moment is split, its sound with it: one edit instead of `split_item`,
  `insert_gap` and `add_clip`. `mode: "overwrite"` moves nothing: the clip takes the place of what is on its track for that time, and
  the sound linked to it. With `sound: false` the sound that was there plays on under the new picture.
- **The user marks the part of a file they want** (in the viewer, keys I and O): `list_assets` has it as `marks` in seconds, and
  `add_clip` without `inSec` and `outSec` takes it. Keep to it unless they ask for something else.
- Not `delete_item` and then a `move_item` for every later clip: many edits, one of them forgotten, and the markers and
  comments left behind. `delete_item` is for when the gap should stay: something else goes there, or the item only lay on
  top.
- **Captions make way.** They never hold a gap open: the time that goes is cut out of them, and one of which next to nothing is
  left goes. The answer's `captions` says which (`shortened`, `removed`): read those again, for a line can now be too short for
  its words. A caption track that is locked or has `ripple: false` stays as it is.
- **A sound that begins before its picture** (or runs on after it) stays with it: cut out the clip before, and the next one comes
  with its sound, as far as that has room. Where the sound begins 0.3 s early, 0.3 s of black can stay: `stopped` says so. Trim
  the start of that sound, then `close_gap`.
- **Read `stopped` and `note`.** Other items can hold a gap open (a title or a sound that runs across the cut): `stopped` names
  them all, their tracks and the seconds left. What is linked to the clip you cut should be cut in the same way. Trim or move the
  others if that is what the user would want, put `ripple: false` on tracks that run on over cuts, else tell them. `note` names locked
  tracks that stayed behind. A linked clip named as out of step had no room to go along on a track with `ripple: false`.
- Several agents at work: `ripple_delete`, `close_gap` and `insert_gap` move everybody's clips. Only the one who planned the parts uses
  them, before the parts start or after they finish.

## Moving, linked clips and copies

- `move_items(items, bySec, byTracks?)` moves several by one amount in one edit, so they stay in step; not a `move_item` each.
  They stop together at 0 s. Where something is in the way they go on to the next free track or a new one: the answer's
  `items` say where each one is, and `note` why. With `byTracks: 1`, V1 goes to V2, A1 to A2. Markers and comments stay.
- Clips with the same `link` in `get_timeline` belong together: a picture and its detached sound. `move_items`, `ripple_delete` and
  `duplicate_items` take the partners along (`linked: false`: only the named ones). `move_item`, `trim_item`, `split_item` and
  `delete_item` change only the item you name: do the same to its partner, or the sound drifts from the picture.
- `detach_audio(items)` gives the sound of video clips clips of their own, to cut it apart from the picture (a voice that
  goes on under the next shot) or to level it by track.
- `duplicate_items(items)` puts copies right after the last of them. They go to another track when something is there: the
  answer says where each one went. To open room for them first, `insert_gap`.

## Transitions and fades

A cut is the normal way from one shot to the next: most cuts stay hard. A transition says something (time has passed, another
place, a new part), so one kind used for one meaning reads better than a different one on every cut. The project's style
or the user's words come first.

- `set_transition(items, kind?, lengthSec?, align?, sound?, settings?)`: `items` are the clips or scenes **before** the
  cuts. Kinds: `dissolve` (time passes, soft), `dip` through a `color` (a chapter ends; white for a flash), `push` and
  `wipe` (the next point of a list; `direction`), `zoom` (into a detail) and `whip` (energy; short). The same call with an item
  that has one changes only what you give. `remove_transition(items)` makes the cut hard again. When none of the six says it,
  write one: `kind` also takes a transition page (`effects/<name>.html`, `kept:<id>`; `get_guide("effects")`, A transition page).
- `settings: {motionBlur: 50}` on a `push`, `wipe`, `zoom` or `whip` smears the movement as a film camera would (100: twice
  as much; off by default). Use it on short, fast ones, where the picture jumps far from frame to frame.
- **It moves nothing.** The two clips keep their places and lengths, and the transition shows footage that is hidden past the
  cut. So look at what lies there: a clip trimmed right after a word or a blink shows it again in the overlap. `align: "start"` keeps
  the first clip whole up to the cut, `align: "end"` the second from it.
- **Footage that runs out stands still.** `stillSec` says for how long (`item`: the first picture, `to`: the second). Under
  about 0.2 s in a quick push nobody sees it; in a long dissolve it shows. Trim that clip back from the cut and
  `close_gap`, or shorten the transition. A generated clip used from its first to its last frame always has this.
- **Sound** crossfades with the picture, also where it is detached to a track of its own (`linked: false`: only the clips named).
  `sound: false` cuts it hard. On a sound track every transition is a crossfade: a short one (0.1 s) hides a click.
- It plays while the two touch. When one is moved off or deleted the transition waits on the first clip and plays again when they
  meet again; put another clip there and the cut is hard until you set one.
- `set_fade(items, inSec?, outSec?)` is for the beginning and the end of the film, or a clip that stands alone or over others (a
  title, a logo): up from nothing and down to nothing, with the sound. `0` takes it away. Between two clips that touch use `dip`.
- Check with `get_frame` at `cutSec` and once near each end of it.

## Tracks

- **Tags.** `V1` is the backmost picture, higher numbers lie in front of it; `A1` is the first sound track, `C1` the first
  caption track. The user sees and says the same tags. Every tool takes a tag, a name or an id. Tags change when tracks are
  added, moved or deleted, so read `get_timeline` again after that; the answer's `track` says which one was used.
- **Few tracks.** Things that follow each other share one. Before `add_track`, look for one that is free at that time: a new
  track is for something that lies over what is there, or a kind of sound that is set apart (dialogue, music, effects).
- **Captions go on one track**, one after another: `add_caption` without `track` does it. Where a caption is already it
  refuses and names it: change that one. A second caption track is only for captions shown at the same time (a sign while
  someone speaks) or for another language. To check what a voice take says, run speech to text on the file before you place
  it: the job's `lines` have the words, and nothing goes on the timeline.
- **Names.** Name a track for what it holds (`Dialogue`, `Music`, `Titles`), with `add_track` or `set_track`. `color` and
  `group` (tracks with one group name fold together) help the user find their way in a long list.
- **Order.** `move_track(track, position)` among its kind: 1 is `V1`, `A1` or `C1`. `delete_track` the empty ones you made; one
  with items goes only with `withItems: true`.
- **Locked tracks.** The user locked it so that nothing on it changes. Never unlock one without asking. Put new things on
  another track; when the job needs a change there, say what and why, and after their yes `set_track(track, locked: false)`,
  make the change, and lock it again.
- **Follow cuts.** Music, a long voice and a watermark run on over the cuts: before you cut, `set_track(track, ripple: false)`
  on their track. Cuts, closed gaps and room made on other tracks then neither move it nor are held open by it; a clip there
  that is linked to one that moves goes along when there is room, and an edit made on that track itself still ripples. One
  long clip on a track that follows holds nearly every cut open. Leave it on (the default) for dialogue, sound effects, titles
  and captions, which belong to a moment of the picture. `get_timeline` shows `ripple: false` only where it is off; the user
  has the same switch on the track. Ends that should meet the picture (music under a shorter cut) you trim yourself after it.
- **Hidden, muted, solo.** Hidden and muted tracks are left out of the render; with a solo track only solo tracks are heard,
  in the render too. Put back what you switched only to look or listen.

## Markers

`add_marker(atSec, label, kind?, color?)` marks a beat or a chapter, `set_marker` changes the fields you give, `delete_marker`
takes it away. They follow a ripple by themselves: do not move them after one.
`get_timeline` gives the chapters as the text for a YouTube description (`chapters.text`), and in `chapters.problem` why YouTube
would not take them.

## Several timelines in one project

One project can hold the film, a short made of it, a version for a client. They share the media and the scenes; each has its
own tracks, captions, markers and length.

- `edit_timelines(action: "duplicate", name: "Short")` when the user wants another version and the first must stay as it is; `"new"`
  for an empty one. Not a second project, and not a second half on the same timeline behind a gap.
- Your run works on one timeline: the one that was open when it began, until you open or make another. What the user looks at
  meanwhile does not move it. `edit_timelines(action: "list")` says which there are, how long and which is open.
- Editing one item needs no `sequence`: it is found wherever it lies. Adding, cutting, looking (`get_frame`) and rendering
  happen on your run's timeline: pass `sequence` to reach another without moving the user's view.
- `render` exports one timeline. When the user asks for "the video" and there are several, name the one you render.
- One timeline can lie in another as a clip (`apply_ops`: `addItem` with `{type: "sequence", start, sequence, in, out}`, frames): a
  change in it shows wherever it lies. Never one that holds the other, not through a third either.
- **Another shape** (a Short of a wide film): `edit_timelines(action: "duplicate", width: 1080, height: 1920)`. Everything is fitted
  into the new frame, also in the timelines that lie in it (they are copied too), and the wide one stays as it is. Then look at
  every shot (`get_frame`) and move what the frame cuts off. `"resize"` gives a timeline that is there another size. Only timelines
  of one size can lie in each other. `setProject` with a size changes every timeline that has none of its own.
- A copy of the whole project (`new_project` with `copyOf`) is for a separate video, or a version kept before big changes.
- Rename and delete only your own, or when the user asks.

## The media library

- `move_to_folder(assets[], folder?)`: folders of the media library, inside the project (nothing moves on the disk); a new name makes the folder, no `folder` takes the files out. `edit_folder(folder, name? | remove?)` renames or removes one. Put what you import or make for one part of a long video in a folder of its own.
- `remove_media(assets[])`: takes files out of the project, never off the disk; refused when the video uses one. Only when the user asks.
- `relink_media(asset, path, apply?, others?)`: a missing file's new place. Call it without `apply` first: it says how the file differs and which other missing ones it found with it. Tell the user when the length differs.
