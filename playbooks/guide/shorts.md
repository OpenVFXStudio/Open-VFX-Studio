<!-- ovs-guide: {"title":"Shorts and vertical video","about":"A 9:16 video for YouTube Shorts, Reels or TikTok, made from a wide one or new: the project's size, the picture in the tall frame, length, captions, the look-over and the render."} -->
# Shorts and vertical video

**The project decides the shape, not the render.** `render(preset: "shorts")` of a wide project fits the whole wide picture
into the tall file, with bars above and below. Make the project tall first, then render it with that preset.

**A new one:** `new_project` with `width: 1080, height: 1920`.

**From a wide project** the user has open: OVS has no copy of a project, so the edit you change is the only one. Ask first if they
want to keep the wide version (then they make a copy of its folder and open that), and do everything in one run: `undo_run` brings
the wide edit back whole.
1. `apply_ops([{op: "setProject", patch: {width: 1080, height: 1920}}])`. Clips that filled the frame go on filling it (their
   sides are cut off), others keep their size; nothing is stretched.
2. Look at each shot: `get_frame(startSec: 0)` shows up to 16 moments on one sheet. Where the person or thing that matters is cut
   off, move the clip sideways: `set_transform(item, x)` in project pixels (plus is right). Somebody who walks across the frame:
   `set_keys(item, "transform.x", keys)`. A shot that only works wide (a screen, a group) can stay whole: a smaller `scale`, and
   the same clip under it, larger and blurred, or a plain colour.
3. Titles and scenes were laid out for the wide frame: look at each, and make those that do not fit again. The text templates
   fit any size.

**Length.** Pick the one part that stands by itself, with its first words the reason to stay, and take the rest out with
`cut_range`, all in one call. `get_timeline` has the times of the captions' lines in seconds. Which part, and how long, is the
user's call when they did not say it: suggest one with its times.

**Captions** late, after the cutting, since most people watch without sound: `get_guide("captions-text")`, "The word being
said". A few words a line, `size` 72 to 110. Keep them and every title out of the bottom fifth and the right 15% of the frame,
where the apps have their buttons, and off faces.

**Before you say it is done:** one sheet over the whole length (nobody's head cut off, no black, words inside the frame and
long enough to read), then the first second large. Render only when the user asks: `render(preset: "shorts", outFile)`; `black` in
its answer names the places without a picture.
