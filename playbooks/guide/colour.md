<!-- ovs-guide: {"title":"Colour","about":"Grading a clip: exposure and the other basic values, lift, gamma and gain wheels, curves, .cube LUTs (set_grade), giving a grade to other clips (copy_settings), matching two shots (match_grade), and reading the scopes in numbers (read_scopes)."} -->
# Colour

Use this when the user wants a clip lighter, warmer, richer or in a certain look, when two shots of one scene do not
match, or when they give you a LUT. The grade is on **clips of video and images** and on **adjustment clips** (one grade for
all that lies beneath, `add_adjustment`), not on scenes, captions or sound.
Work in the loop: **read** (`read_scopes`, `get_frame`), **change** (`set_grade`), **read again** at the same moment.

## The order of work

1. **Balance first.** `read_scopes(atSec)` says where the darks, the middle and the lights lie (percent of the range) and
   how red, green and blue sit in each third (`balance`). A neutral picture has nearly equal numbers there; a grey wall that
   reads 52, 48, 41 is yellow. Fix exposure, then the cast.
2. **Match the shots** of one place to each other, before any look.
3. **The look** last, the same on all of them: `copy_settings(from, to[], what: ["color"])`, or one LUT at the same strength.

Small steps: a wheel of 0.05 to 0.15 is plain to see, 0.3 is strong. If a value has to go past 0.5, something before it is
wrong (exposure, most often).

## `set_grade(item, ...)`

Only what you give changes; `null` takes a value away; `reset: true` first takes all of it away. In the order they work:

- `exposure` (-3..3 stops), `contrast`, `saturation`, `temperature` (negative cooler, positive warmer), `vibrance`
  (-1..1, 0 neutral).
- The wheels, each one number for the three channels or `[red, green, blue]`, -1..1:
  - `lift`: the dark end. Up lifts black to grey (faded), down deepens it. White stays.
  - `gamma`: the middle. The ends stay, so it is the safest way to make a face lighter.
  - `gain`: the bright end. Black stays.
  - To take a cast out, lower the channel there is too much of, in the third where it shows (`balance`): a blue shadow
    is `lift: [0, 0, -0.04]`. Moving one channel moves the brightness too; give the others half of it the other way to
    keep it (`[0.02, 0.02, -0.04]`).
- The curves: `curveR`, `curveG`, `curveB` for a channel, then `curve` for all, as points `[in, out]` from 0 to 1, at most
  16, smooth between them and never past them. More contrast without moving the ends: `[[0, 0], [0.25, 0.2], [0.75, 0.8],
  [1, 1]]`. Faded blacks: `[[0, 0.06], [1, 1]]`.
- `lut`: a `.cube` file in the project's `luts/` folder, last of all, with `lutStrength` 0..1. `add_lut(paths[])` copies
  the user's files there; `list_luts` names them. A LUT for a camera's log footage expects that footage: on a normal clip
  it looks burnt. If a LUT is too much, start at 0.5.

Common looks: warm evening `temperature: 0.15, gain: [0.05, 0, -0.06], lift: [-0.01, 0, 0.02]`; cool night
`exposure: -0.4, temperature: -0.2, saturation: -0.2, lift: [-0.01, 0, 0.03]`; teal and orange `lift: [-0.03, 0.01, 0.04],
gain: [0.06, 0.01, -0.06]`.

## One colour only

`pick` keeps everything above to the parts of the picture near one colour: a red coat, the sky, a green wall. Take the
colour as the clip's own picture shows it (`get_frame`, before its grade).

- `pickRange` (0..1, 0.2 when not given): how far from it still counts whole. A colour's light and dark sides count as one;
  other hues are far. Skin against wood or sand lies close: 0.05 to 0.1 there.
- `pickEdge` (0..1, 0.1): how softly it ends. `pickInvert: true`: everything but that colour.
- Look before you change anything: `get_frame(atSec, picked: <item>)` shows what is picked as it is, the rest dark and grey.
- "Only this face", not every skin in the shot: an adjustment clip with a mask on the face, and the pick in its grade. Both
  hold.
- One thing in colour, the rest black and white: `pick`, `pickInvert: true`, `saturation: -1`.

`pick: null` gives the whole picture back.

## Over time

`set_keys(item, "color.<value>", keys)` keys the five basic values, each channel of a wheel (`color.liftR` … `color.gainB`)
, `color.lutStrength`, `color.pickRange` and `color.pickEdge`. Curves and the LUT itself do not change over time: cut the clip there, or key the LUT's strength.
`set_grade` replaces the keys of the values you give it.

## Two shots that should match: `match_grade(item, to, atSec?, toAtSec?)`

Sets the clip's three wheels so its darks, middle and lights land where the other's do. Its other values stay. Give the
two moments where both show the same things (the same face, the same wall); without them the middle of each clip is
compared. It fits levels, not content: between two different scenes it only brings them nearer, and a shot with a big red
car will pull the other toward red. Look at both frames after; `lift`, `gamma` and `gain` can be changed from there.

## Check

`read_scopes` at the same moments before and after: `clipped` should not have grown (a percent or two in a lamp or the
sky is fine), and the darks should still reach near 0 unless the look is faded. Then `get_frame`: skin should look like skin.
The user's Colour tab shows the same values and the same picture; nothing you do here is hidden from them.
