<!-- ovs-guide: {"title":"Keyframes and looks","about":"Making a clip or scene move, fade, zoom, crop or change colour over time with keys (set_keys), the extra transform fields, the colour grade, and the built-in shake, zoom punch, push-in and flash (add_effect): key time, eases, ranges, and how to check the result."} -->
# Keyframes and looks

Use this when something should change over time (a slow zoom, a fade, a colour shift, a shake on a hit) or sit in a
new place (a crop, a flip, a different pivot). Work in the loop: **look** (`get_frame`), **change**, **check**
(`get_frame` at the start, the middle and the end of the change), then tell the user what you did.

## Keys: `set_keys(item, property, keys)`

A key is a moment and the value the property has then: `{atSec, value, ease?}`. `atSec` is in **timeline seconds**, as
in every other tool. OVS stores the key on the clip's own frame (a frame of its footage, a scene's own frame for a
scene), so a clip that is trimmed, split or moved keeps each key on the same picture. You never convert it yourself.

- Before the first key and after the last, the value holds. Between two keys it moves with the ease of the **earlier**
  key: `linear` (the default), `hold` (stays until the next key, then jumps), `in` (starts slow), `out` (ends slow),
  `inOut` (both). Use `out` for a thing arriving, `in` for leaving, `inOut` for a move that starts and ends at rest.
- `keys` as a plain number removes the keys and sets that value. Giving keys replaces the keys the property had; to
  add one key, send the whole list. Read the current keys from `get_timeline` (a keyed number is `{keys: [{f, v,
  ease?}]}`, `f` in the clip's own frames).
- Two keys on one picture frame are refused; keep them at least one frame apart.
- Every property takes keys: `transform.x`, `y`, `scale`, `scaleX`, `scaleY`, `rotation`, `opacity`, `anchorX`,
  `anchorY`, `cropLeft`, `cropRight`, `cropTop`, `cropBottom`; on clips also `color.exposure`, `contrast`,
  `saturation`, `temperature`, `vibrance` and `volumeDb`. Scenes take the transform ones only.
- A fade of sound is `volumeDb` keys (for example 0 dB at the start of the fade, -60 at its end). `level_audio` keeps a
  fade: it moves every key by the same dB.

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
Set them with `set_keys` (a plain number as `keys` is fine for a constant grade). The grade is on clips only.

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
a look when it is the usual effect (a shake on an impact, a flash on a cut).

## Check

`get_frame` at the moments that matter: just before, inside and after. For a flash look at the peak (about a frame
after `atSec`); for a shake compare two frames inside it. When the user's picture has a mask or a crop, the flash and
the grade leave transparent places transparent.
