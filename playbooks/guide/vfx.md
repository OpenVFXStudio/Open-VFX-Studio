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
