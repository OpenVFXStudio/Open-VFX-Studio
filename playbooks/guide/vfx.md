<!-- ovs-guide: {"title":"VFX on clips","about":"Masks, cut-outs, subject on top, background replacement and object removal on clips: the look, find, act, check loop, targets, putting a logo, sign or screen into a picture so that it belongs there, and doing it on your own inside a task."} -->
# VFX on clips

VFX (masks and effects on clips; the same actions the user has in the VFX tab). Work in this loop: **look**
(`get_frame`), **find** (`find_objects(item, query)` gives every match with a box and a numbered picture; queries in
English), **act**, **check** (`get_frame` again, a few moments of the clip), then tell the user what you kept,
removed or replaced, and where. Targets are `{what}` (words: the best match), `{box}`/`{points}` (0..1 of the frame),
or `{comment}` (the box the user drew on a review comment: "remove this" + a box means `remove_object` with that
comment). Actions: `make_mask(item, method: "select"|"cutout", target?)`, `set_mask` (invert, feather, grow,
remove), `subject_on_top` (it adds an empty "Behind subject" track: put titles or scenes there to show them behind the subject), `replace_background(item, asset)`,
`remove_object(item, target)`; masks and removals are jobs: wait with `get_job(id, waitSec: 60)` rather than asking again and again. When several matches fit, pick by the user's
words ("the one on the left") or ask. You may use these on your own inside a task the user gave you (a title behind
the speaker, a distracting logo in a key shot): do it in a run, so one undo takes it back, and say plainly what you
changed, above all anything removed that the user did not mention. A tool that answers "This needs …" names the
model to install: install it with `install_model` (verified) and say the size. Other models can do it too (`get_guide("models")`,
A model for one of OVS's tools: `remove-object`, `cut-out`, `upscale-video`), such as one that knows time when a removal flickers. The job's result
names the `model` that did it. Which one is the user's choice in the VFX tab; `model` in the call takes another for that time.

**A clip that looks soft** (a low resolution, or zoomed in): `upscale_clip(item, size?)` draws it larger with an installed model. `size: "project"`
is as many pixels as it needs where it stands, more only costs time. Compare small faces and letters with the original: it draws
detail, it does not find it.

## Putting something into a picture or clip

A logo on a card, a new sign, words on a screen: it must look as if it had been there when the camera ran. A flat box laid
over the old letters at a guessed place is not that.

1. **Find the place, do not guess it.** `find_objects(item, query)` for the thing it sits on, then its corners read off a
   large `get_frame`.
2. **Fill the whole surface**, not a patch on top of the old print: the card's whole face, the screen to its rim. What was
   there may not show at any edge.
3. **Its angle.** Seen straight on, `set_transform` is enough. A surface seen at an angle needs its four corners on the
   four corners of the place: write an HTML scene with a transparent ground (`get_guide("scenes-html")`) and a CSS
   `matrix3d` worked out from those corners.
4. **What lies in front stays in front** (a finger, a clip, hair): `subject_on_top(item, target)` with that thing as the
   target, and your picture on the "Behind subject" track.
5. **Its light.** Take the darkest, the lightest and the tint from what is around it, keep the shadows and shine that fall
   across it, and make its edges as soft, and its picture as grainy, as the footage. Pure white and pure black stand out.
6. **In a moving clip** it follows: `track_object(item, box, size: true, turn: true)`. That moves, sizes and turns it; it does not
   change the angle it is seen from. When that changes in the shot, give the scene its corners at several times, or say it
   does not hold.
7. **Look at it large**, before and after, at the start, the middle, the end and wherever something passes in front.

When an installed image model edits pictures, it can be the better way for a still: compare both before you choose.

## Chroma key, drawn masks, adjustment clips

- `set_chroma_key(item, color?, range?, edge?, spill?, remove?)` takes a green or blue screen out of a clip. Read the screen's
  own colour off a frame (`get_frame`; the middle of the screen, never a pure green), then look at the edges against what
  is beneath: screen left over = more `range`; holes in the subject = less; a hard edge = more `edge`; a green rim = more
  `spill`. Without a screen behind the subject use `make_mask`.
- `set_shape_masks(item, shapes[])` keeps what lies in a drawn shape: `{kind: "rect"|"ellipse"|"pen", x, y, w, h, rotation?,
  feather?, invert?, points?}` in project pixels, `x, y` the shape's middle from the middle of the frame. `invert` makes it a
  hole. Any number may be keys (`[{atSec, value, ease?}]`): look at frames along the clip and give a place for each to
  follow something. The list replaces the one before; an empty one takes the masks off.
- `track_object(item, box | point, method?, size?, turn?, atSec?)` makes something follow what moves in the video: a name over
  a person, a picture on a wall, a drawn mask over a face (`shape`, no box needed). Put the item in its place at `atSec`
  first, then say what to follow there. `method: "object"` uses the user's own models (one that follows points, one that
  outlines) and finds the thing again after it was hidden; when one is missing the answer says which job: ask the user, then
  bring one in (`get_guide("models")`, A model for one of OVS's tools). `method: "area"` needs no model: a flat spot with
  a pattern (a sign, a screen, a car door). It stops where it loses the spot: the result's `lost` says the second, and what
  was found stays. Then go on from there by hand (`set_keys`) or with `"object"`. What it writes are plain keys.
- `reframe(items?, find? | box? | point?, atSec?, method?, whole?)` moves a clip that is larger than the frame (a wide video in an
  upright or square timeline) so that the person stays in it, each shot by itself: `get_guide("shorts")`.
- `set_steady(item, amount?, remove?)` takes the shake of a held camera out of a clip, no model needed. All of it is the default;
  0.5 to 0.7 looks more natural for footage meant to feel held. The picture is enlarged a little so no edge shows. Do it before
  `track_object` on the same clip: both know of each other, but a place you read from a frame is of the steadied picture.
- `add_adjustment(startSec, durationSec, color?, track?)` puts one colour or built-in look (`add_effect`) on everything
  beneath it for its time, instead of the same on every clip; `set_keys` with `color.*` moves it. With drawn masks it
  changes only that part of the picture (a darker sky, a brighter face).
