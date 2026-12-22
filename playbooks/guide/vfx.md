<!-- ovs-guide: {"title":"VFX on clips","about":"Masks, cut-outs, subject on top, background replacement and object removal on clips: the look, find, act, check loop, targets, and doing it on your own inside a task."} -->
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
model to install: install it with `install_model` (verified) and say the size.

## Chroma key, drawn masks, adjustment clips

- `set_chroma_key(item, color?, range?, edge?, spill?, remove?)` takes a green or blue screen out of a clip. Read the screen's
  own colour off a frame (`get_frame`; the middle of the screen, never a pure green), then look at the edges against what
  is beneath: screen left over = more `range`; holes in the subject = less; a hard edge = more `edge`; a green rim = more
  `spill`. Without a screen behind the subject use `make_mask`.
- `set_shape_masks(item, shapes[])` keeps what lies in a drawn shape: `{kind: "rect"|"ellipse"|"pen", x, y, w, h, rotation?,
  feather?, invert?, points?}` in project pixels, `x, y` the shape's middle from the middle of the frame. `invert` makes it a
  hole. Any number may be keys (`[{atSec, value, ease?}]`): look at frames along the clip and give a place for each to
  follow something. The list replaces the one before; an empty one takes the masks off.
- `add_adjustment(startSec, durationSec, color?, track?)` puts one colour or built-in look (`add_effect`) on everything
  beneath it for its time, instead of the same on every clip; `set_keys` with `color.*` moves it. With drawn masks it
  changes only that part of the picture (a darker sky, a brighter face).
