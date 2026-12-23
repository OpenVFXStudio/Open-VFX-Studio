<!-- ovs-guide: {"title":"Keyframes and looks","about":"Making a clip or scene move, fade, zoom, crop or change colour over time with keys (set_keys), the extra transform fields, the colour grade, the built-in shake, zoom punch, push-in and flash (add_effect), and a clip's speed (slow motion, fast motion, reverse, a speed ramp: set_speed): key time, eases, ranges, and how to check the result."} -->
# Keyframes and looks

Use this when something should change over time (a slow zoom, a fade, a colour shift, a shake on a hit), play at another
speed (slow motion, fast motion, backwards) or sit in a new place (a crop, a flip, a different pivot). Work in the loop: **look** (`get_frame`), **change**, **check**
(`get_frame` at the start, the middle and the end of the change), then tell the user what you did.

## Keys: `set_keys(item, property, keys)`

A key is a moment and the value the property has then: `{atSec, value, ease?}`. `atSec` is in **timeline seconds**, as
in every other tool. OVS stores the key on the clip's own frame (a frame of its footage, a scene's own frame for a
scene), so a clip that is trimmed, split or moved keeps each key on the same picture. You never convert it yourself.
The one exception is `speed`, which is the clip's own timing: its keys are in timeline time (see Speed below).

- Before the first key and after the last, the value holds. Between two keys it moves with the ease of the **earlier**
  key: `linear` (the default), `hold` (stays until the next key, then jumps), `in` (starts slow), `out` (ends slow),
  `inOut` (both). Use `out` for a thing arriving, `in` for leaving, `inOut` for a move that starts and ends at rest.
  Stronger curves: `smooth` (rests at both ends), `snappy` (rushes, then settles slowly), `overshoot` (passes the next
  key by a tenth of the change and comes back: pop-ins, scale, rotation; not for opacity, crop or speed).
- A curve of your own is `ease: "bezier"` on the earlier key, with `out: {x, value}` on it and `in: {x, value}` on the
  next key: `x` is the share of the time between them the handle reaches over (0 to 1), `value` how far its end is above
  that key's own value. CSS `cubic-bezier(x1, y1, x2, y2)` over a change of `D` is `out: {x: x1, value: y1 * D}` and
  `in: {x: 1 - x2, value: (y2 - 1) * D}`. The user sees and bends these curves in the graph under the timeline.
- `keys` as a plain number removes the keys and sets that value. Giving keys replaces the keys the property had; to
  add one key, send the whole list. Read the current keys from `get_timeline` (a keyed number is `{keys: [{f, v,
  ease?, in?, out?}]}`, `f` in the clip's own frames, a handle's height as `v`; named curves are stored as `bezier`).
- Two keys on one picture frame are refused; keep them at least one frame apart.
- Every property takes keys: `transform.x`, `y`, `scale`, `scaleX`, `scaleY`, `rotation`, `opacity`, `anchorX`,
  `anchorY`, `cropLeft`, `cropRight`, `cropTop`, `cropBottom`; on clips also `color.exposure`, `contrast`,
  `saturation`, `temperature`, `vibrance`, `liftR` … `gainB` (a wheel's channel) and `lutStrength`, `volumeDb` and `speed`. Scenes take the transform ones only.
- A fade of sound is `volumeDb` keys (for example 0 dB at the start of the fade, -60 at its end). `level_audio` keeps a
  fade: it moves every key by the same dB.

## Speed: `set_speed(item, speed)`

`speed` is a ratio of the clip's footage: `1` is normal, `0.5` is half speed (slow motion), `2` is double, anywhere from
`0.1` to `16`. A negative number plays the clip backwards: `-1` is normal speed in reverse, `-0.5` slow reverse. `1`
takes the speed away. It works on clips of video or audio, not on scenes, captions, blurs or stills.

- The clip keeps the stretch of footage it showed, so its **length changes**: half speed doubles it, double speed halves
  it. The answer's `lengthSec` says the new length. Slower than the footage repeats frames; the sound follows with its
  pitch kept (reversed sound plays reversed).
- `smooth: true` makes the frames in between, so slow motion does not stutter: the file's own when it was filmed at a high
  frame rate, else from an installed `frames-between` model. The answer has the job as `smooth` (`get_job`), or `smoothError` when it
  cannot be done (the speed is set all the same). Decide the speed and length first: another speed is made anew. Look at a few
  frames in between (hands, thin things); `smooth: false` goes back to repeated frames.
- Nothing else moves. If a longer clip would run into the next item on its track, it **stops there** and shows less of
  its footage; the answer then has `shortened: true`. To keep all of it, make room first (`move_item` the items after
  it) and then set the speed.
- Keys you set on the clip (position, opacity, colour, effects such as a flash) **stay on the same frame of the
  footage**: a flash on a punch still lands on the punch after you slow it down. They move on the timeline, so read
  `get_timeline` again before placing anything by seconds.
- A **speed ramp** is keys: `speed: [{atSec, value, ease?}]` in timeline seconds (`set_keys` with `property: "speed"`
  takes the same list). Between two keys the speed moves with the ease of the earlier key; before the first and after the
  last it holds. A ramp cannot cross 0: it stays forward or stays backwards (split the clip to go from forward to
  backwards).
- A ramp into a moment (a hit at 4 s: normal, slowing to a fifth just before it, back to normal): `[{atSec: 2, value: 1},
  {atSec: 3.5, value: 0.2, ease: "out"}, {atSec: 4.5, value: 0.2}, {atSec: 5, value: 1}]`. The keys are timeline
  seconds of the clip as it is, but the slow stretch pushes what comes after it later, the hit too: read `get_timeline`
  again after setting the ramp, find where the hit is now (`get_frame` around it), and give the keys again around that
  time.
- Two keys on one frame are refused. Giving keys again replaces the ramp, and the picture does not jump when the new ramp
  goes the same way as the old one.
- A copy made by `subject_on_top` follows its original's speed.

Check with `get_frame`: once inside the clip, once at the end of the ramp, once after. For a reverse look at the first and
the last frame of the clip, which swap. Frames repeat in slow motion; that is not a stall.

## Transform fields: `set_transform`

`x`, `y` (project pixels from the centre), `scale` (1 = as placed), `rotation` (degrees), `opacity` (0..1), and:
`scaleX`, `scaleY` (multipliers of `scale` along the frame's own axes, after rotation), `anchorX`, `anchorY` (pixels
from the picture's centre: the pivot that rotate and scale turn around; moving the anchor alone moves nothing),
`cropLeft`, `cropRight`, `cropTop`, `cropBottom` (0..1 of the picture as shown, after a flip), `flipX`, `flipY`
(true/false), `blend` (`normal`, `add`, `screen`, `multiply`). A number given to `set_transform` replaces the keys that
field had.

## Colour grade

`color.exposure` is -3..3 stops; `contrast`, `saturation`, `temperature` (negative cooler, positive warmer) and
`vibrance` are -1..1 with 0 neutral. A mild grade is a few tenths: `exposure 0.3`, `contrast 0.15`, `saturation 0.2`.
Set them with `set_grade`, which also takes wheels, curves and a LUT, and use `set_keys` when they change over time. The grade
is on clips and adjustment clips; read `get_guide("colour")` for grading.

## Built-in looks: `add_effect`, `set_effect`, `remove_effect`

Four looks for a clip: `shake` (the picture jolts about), `zoomPunch` (a quick zoom in that settles back), `pushIn` (a
slow zoom in) and `flash` (a colour fade over the picture, white by default). Settings (all optional): `atSec` (where it
starts, timeline seconds; default the start of the clip), `lengthSec`, `strength`, `speed` and `seed` (shake),
`color` (flash, `#rrggbb`). Defaults: shake 0.5 s at 20 px; zoomPunch 0.4 s, 0.2 (20%) extra zoom; pushIn 2 s, 0.15;
flash 0.3 s, full white.

A look is its own entry in the clip's effects with its own keys, so it **never overwrites** the keys you set with
`set_keys`: a push-in on a clip that already has a slow pan is both at once. `add_effect` answers the effect's id; change
it with `set_effect(item, id, settings?, on?, index?)` (only the settings you give change) and take it off with
`remove_effect`. To place a hit on the beat, `add_effect` once per hit with the `atSec` of each.

Choose your own keys (`set_keys`) when the move is specific to the shot (a pan that ends on the speaker's face); choose
a look when it is the usual effect (a shake on an impact, a flash on a cut). For a look none of these gives (a glow, a colour look, a glitch, film grain), use or write an effect page: `add_effect` takes `builtin:<name>`, `kept:<id>` or a page in `effects/`, and its number settings take keys with `set_keys` (`effects.<id>.<setting>`); read `get_guide("effects")`.

## Check

`get_frame` at the moments that matter: just before, inside and after. For a flash look at the peak (about a frame
after `atSec`); for a shake compare two frames inside it. When the user's picture has a mask or a crop, the flash and
the grade leave transparent places transparent.
