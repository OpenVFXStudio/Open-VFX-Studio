# Conformance corpus

Language-neutral JSON cases that pin down the behaviour of the project core: applying ops, planning undo, and
resolving a timeline to layers. The TypeScript implementation generated and passes them; the Rust core
(plan 1b tasks 4, 5 and 7) loads the same files and must reproduce every `expect` exactly.

```
conformance/
  ops/*.json       apply cases      -> applyOps            (Rust task 4)
  history/*.json   undo-plan cases  -> History.undoPlan    (Rust task 5)
  resolve/*.json   resolve cases    -> resolveTimeline     (Rust task 7)
  grade/tables.json a colour block at a frame -> gradeAt, gradeTable (pro editor stage 4; TS grade.ts, Rust grade.rs)
  graph/graph.json filter graphs    -> buildGraph          (Rust task 7; frozen, see below)
  keys/scalar.json keyed numbers    -> valueAt             (keyframes stage 1; TS keys.ts, Rust keys.rs)
  keys/values.json a layer per frame -> layerValuesAt, layerPagePropsAt (keyframes stage 1, effect pages stage 3;
                                                         TS values.ts, Rust compose/values.rs)
  keys/timemap.json a clip speed map -> keyTime, speedLength, … (clip speed stage 2; TS timemap.ts, Rust timemap.rs)
  keys/cuts.json   transitions, fades -> cutLook, rampOpacity, rampGain, sequenceCuts, heldFrames, layerValuesAt
                                                         (TS cuts.ts, Rust cuts.rs)
  plan/plan-cases.json a planned timeline edit -> rippleDelete, moveItems, pasteSettings, … then applyOps (TS plan.ts, settings.ts, replace.ts, Rust plan.rs, settings.rs, replace.rs)
  captions/stack.json captions shown together -> stackShifts / stack_shifts (TS caption-stack.ts, Rust ovs-render caption_stack.rs)
  captions/words.json the times of a caption's words -> retext, cutWords, … (TS caption-words.ts, Rust caption_words.rs;
                                                         written by scripts/gen-caption-words.ts)
  sound/levels.json how loud each source is on each side at a frame -> layerLevels (mixer; TS levels.ts; the Rust side
                                                         renders the project and measures it, ovs-render tests/sound.rs)
  effects/headers.json an effect page -> parseEffectHeader / parse_effect_header (effect pages stage 3;
                                                         TS packages/scene/src/effect-header.ts, Rust effect_page.rs)
  adjust/filters.json an adjustment clip's SVG filter -> adjustFilter (written by apps/studio/test/adjust.test.ts;
                                                         crates/ovs-render/tests/adjust_parity.rs draws it beside the render)
  effects/picture.json where a clip's picture lies in its effect frame -> pictureRect / picture_rect (ovs_picture;
                                                         TS effect-protocol.ts, Rust effects/pump.rs; ffmpeg checked)
```

Every file is a JSON array of cases. A case's `name` is unique within its folder. Files are committed and are the
source of truth: `scripts/gen-conformance.ts` writes ops/history/resolve/keys from `@ovs/project` (`pnpm exec tsx
scripts/gen-conformance.ts`; re-running leaves `git diff` empty), and `packages/project/test/conformance.test.ts`
replays them against `@ovs/project` so a hand edit or a TS-side drift fails loudly.

`graph/graph.json` was generated from the TypeScript `buildGraph` of `@ovs/render`, which was deleted with the rest of
the TypeScript core in plan 1b task 17 (together with its generator, `scripts/gen-graph-golden.ts`; both are in git
history). The file stays committed and is no longer regenerated (a filter
added since is written into it by hand: `ovs_media::KEEP_PLACE`, 2026-12-23); `crates/ovs-render/tests/conformance_graph.rs`
checks the Rust graph builder against it.

## Determinism

Nothing varies per run. Every id, timestamp and actor is spelled out in the generator, and while cases are built
`Math.random` and `Date.now` throw, so an op that would invent an id fails generation instead of leaking noise.
Consequences for implementers:

- Cases never rely on generated ids. Wherever TS would pick an id (`splitItem` without `rightId`, `addTrack`
  without `id`, an item without `id`, ...) the case supplies one. Generated-id behaviour is not part of the corpus.
- History timestamps (`at`, `startedAt`, `endedAt`) are fixed ISO strings; they are inputs, never compared.
- JSON has no `undefined`: a `setAsset` patch takes an optional field away with `null` (for the fields every asset has,
  `null` is a value). Optional fields that are absent in TS are absent in JSON; `null` always means a real null.
- Compare JSON semantically (key order is irrelevant). Arrays are ordered and the order is part of the contract
  (sequences in the state, tracks, items sorted by start, `inverse` ops, `conflicts`, `dirtySequences`).
- Numbers: integers are exact. The only non-integers are `inSec` in resolve cases (`frames / fps`, an IEEE double
  as printed by JS); compare them as f64 equal.

## Shared types

`state` is `{ "project": Project, "sequences": Sequence[] }` using the project folder format (`project.json` shape for
`project`, `sequences/<id>.json` shape for each sequence). `sequences` is an array (not a map) so its order is
defined; it follows the TS `Map` insertion order, i.e. the order of `project.sequenceIds` as sequences were added.
`Actor` is `{ "kind": "human" | "agent", "name": string }`. `Op` is the wire op (see `packages/project/src/ops.ts`).

## `ops/*.json`: apply cases

```jsonc
{
  "name": "…",
  "state": { "project": {…}, "sequences": [ … ] },   // state before
  "actor": { "kind": "human", "name": "josh" },
  "locks": { "c1": { "kind": "human", "name": "josh" } },   // optional: itemId -> holder
  "ops": [ … ],                                              // one applyOps batch, all-or-nothing
  "probe": { "items": ["p17"] },                             // optional, see below
  "expect": …
}
```

`expect` is one of:

- success: `{ "state": {project, sequences}, "inverse": Op[], "touched": { itemId: versionAfterBatch }, "dirtySequences": string[] }`
- failure: `{ "error": { "code": "StaleVersion"|"Locked"|"Overlap"|"NotFound"|"Invalid", "item"?: string } }`

A failure leaves the state unchanged (all-or-nothing); error messages are not part of the contract, only `code` and
`item` (when the key is present it must match; when absent the error carries no item).

`probe` is used by the 5,000-item case (`scale.json`) to keep the file small: instead of `state`, `expect` holds
`"itemCounts": { "<sequenceId>/<trackId>": n }` for every track and `"items": { id: Item }` for the probed ids
(the full item as it must be after the batch; an id that is gone is absent).

Follow-up cases chain: the input state of an "undo" case is the `expect.state` of the case before it and its `ops`
are that case's `expect.inverse`, so inverses, version monotonicity (R14/R17) and redo are checked by applying
them, not by comparing hand-written values.

Case files: `versions` (expect/StaleVersion, R14 ABA, R17, coalesced inverse, restoreItems edge cases), `locks`,
`overlap`, `split`, `trim` (R2 on clip/scene/caption/nested sequence), `track-kinds` (R16), `items`, `set-item`,
`errors` (NotFound/Invalid/malformed, atomic batch), `id-rules` (I5), `tracks-markers-comments`,
`assets-sequences`, `inverse` (forward + undo case for every op), `inverse-order` (R15/R19 index handling),
`scale` (5,000 items), `set-track` (a track's off switch), `track-fields` (track fields, `moveTrack`, `removeTrack` with
its items, locked tracks, clip `link`s, marker colours), `blur` (blur items: R16, checks, trim, split, set), `caption-looks` (the `look` of a caption track and of a line),
`caption-heard` (a line a speech model wrote, until somebody changes it).

## `history/*.json`: undo-plan cases

Inputs: the history (`entries` and `runs`, exactly as `history/history.jsonl` rebuilds them), the current `state`,
the undo `target`, and `force`. The expectation is what the core's undo does with them.

```jsonc
{
  "name": "…",
  "state": { "project": {…}, "sequences": [ … ] },   // current state, after all the entries
  "history": { "entries": Entry[], "runs": Run[] },   // oldest first; Entry/Run as in packages/project/src/history.ts
  "target": { "runId": "r1" } | { "entryId": "h4" },
  "force": false,
  "withState": true,   // true: pass the current state to undoPlan (R35 non-item guards). The core always does.
  "expect": …
}
```

Procedure the expectation encodes (the core's `undo`):

1. `currentVersions(id)` = the version of the item with that id anywhere in `state` (undefined when absent).
2. `plan = undoPlan(target, currentVersions, withState ? state : none)` giving `{ ops, conflicts }`. An unknown
   run or entry id throws.
3. If `plan.conflicts` is non-empty and not `force`, nothing is applied. Otherwise the plan's ops are applied as
   one batch (actor `{human, josh}`, no locks) and the target's live entries are marked undone.

`expect`:

- `{ "throws": true }` when planning throws (unknown target); nothing else is present.
- otherwise `{ "ops": Op[], "conflicts": string[], "applied": bool, "undone": number, "markedUndone": string[], "state": {…} }`
  plus, when `applied` and `ops` is non-empty and the batch applies: `"inverse": Op[]` and `"touched": {…}`.
  `ops` and `conflicts` are the plan (exact, ordered). `applied` is `conflicts.length == 0 || force`.
  `undone` is the number of `restoreItems` entries in `ops` when applied, else 0. `markedUndone` is the ids of the
  entries newly marked undone (empty when not applied). `state` is the state after (unchanged when not applied).
  If applying the plan fails, `"error": { code, item? }` replaces `undone`, `markedUndone`, `inverse`, `touched` and `state`.
- conflict labels: bare item ids for item conflicts, and `comment:<id>`, `track:<id>`, `asset:<id>`, `sequence:<id>`,
  `marker:<id>` for R35 non-item conflicts.

Case files: `undo-plan` (coalescing, per-item `expect`, created/deleted items, conflicts with and without `force`,
ABA via id reuse, sandwiched edits, undone entries counting as part of the run, redo, throwing targets),
`non-item-guards` (R35: comment status, non-empty track, asset in use, edited sequence, a track switched again, plan
phases) and `tracks` (tracks and markers changed, moved and removed with other edits in between).

## `resolve/*.json`: resolve cases

```jsonc
{
  "name": "…",
  "project": Project,
  "sequences": [ Sequence, … ],     // every sequence resolvable by id
  "sequence": "q1",                 // the root sequence to resolve
  "range": { "start": 0, "end": 90 },   // frames on the root timeline, [start, end)
  "projectDir": "C:\\proj dir",     // base for relative asset paths ("" = leave them as they are)
  "expect": { "layers": Layer[] } | { "error": { "code": "Invalid" } }
}
```

`Layer` is exactly the TS shape from `packages/project/src/resolve.ts` (`kind`, `z`, `start`, `end`, `itemId`,
`source`, `transform`, `volumeDb`). `z` is the 0-based rank after sorting by (track index, item index) path through
nested sequences. Paths join with `/` after converting `\` to `/`; absolute paths (drive letter, leading `/` or `\`)
are returned untouched. A clip's page effects that are on (stage 3) ride in `pages`, its presets that are on in
`effects`; a `keys/values.json` case whose layer has `pages` also expects `pages`: each page's props at each frame.

## `keys/scalar.json`: keyed number cases

```jsonc
{
  "name": "…",
  "keyed": 7 | { "keys": [ { "f": 0, "v": 0, "ease": "in" }, … ] },   // a plain number, or keys sorted by distinct f
  "frames": [ -5, 0, 2.5, … ],   // query frames, may be fractional
  "expect": { "values": [ … ] }  // valueAt(keyed, frame) for each frame, in order
}
```

Values compare as exact f64: both implementations use the same operations in the same order (eases are cubic
polynomials using only + − × ÷; see `packages/project/src/keys.ts`), so no tolerance is allowed. Before the first key
the first value holds; at or after the last key the last value holds; `hold` keeps the segment's start value until the
next key.

## `keys/timemap.json`: clip speed time map cases

```jsonc
{
  "name": "…",
  "map": { "speed": 0.5 | { "keys": [ … ] }, "from": 10, "cut": 0 },  // speed (keys in speed frames), map start, speed frames cut off the start
  "frames": [ 0, 1, 2.5, … ],   // timeline frames from the clip's start; may be fractional
  "len": 24,                    // the clip's length in frames (for range and timeline)
  "source": 24,                 // source frames to pass (for length)
  "keys": [ 8, 10, … ],         // source frames of source-time keys (for timeline)
  "expect": {
    "keyTimes": [ … ],          // keyTime(map, t): forward from + dist(cut + t); reverse from - dist(cut + t) - 1
    "shown": [ … ],             // the source frame shown: forward floor(kt + 1e-9), reverse ceil(kt - 1e-9)
    "keyFrames": [ … ],         // floor(kt + 0.5): the frame a key at that timeline frame is stored on
    "length": 24,               // the smallest len >= 1 with dist(cut + len) - dist(cut) >= source - 1e-9
    "range": { "in": 10, "out": 34 },   // the first and last shown frame over `len`, out exclusive
    "timeline": [ 0, null, … ]  // for each of keys: the first timeline frame whose rounded key time reaches it, or null
  }
}
```

`r(i) = |valueAt(speed, i)|`. A plain speed `s` gives `D(m) = m * |s|`. Keys with first frame `a` and last `b` use the
per-frame sum `P(a) = 0`, `P(i + 1) = P(i) + r(i)`; `D(m) = (m - a) * r(a)` for integer `m <= a`, `P(m)` inside,
`P(b) + (m - b) * r(b)` for `m >= b`; a fractional `m` is `D(floor m) + (m - floor m) * r(floor m)`.
`dist(m) = D(m) - D(0)`. Values compare as exact f64: no `pow`, `sin` or `exp` anywhere (see
`packages/project/src/timemap.ts`).

## `plan/plan-cases.json`: planned timeline edits

```jsonc
{
  "name": "…",
  "state": { "project": {…}, "sequences": [ … ] },   // state before
  "sequence": "q1",                                  // the sequence to plan in
  "call": { "fn": "rippleDelete", "items": ["b"] },  // the planner and its arguments, see below
  "expect": {
    "state": { "project": {…}, "sequences": [ … ] }, // after the plan's ops, applied as one batch (human, no locks)
    "stopped": null | { "why": "locked" | "noRoom" | "collision" | "drifted", "track": "V2",
                        "held": { "tracks": ["V2", "A1"], "linked": [] } },  // a ripple that was held up only
    "created": ["i-1"]                               // detachAudio and duplicateItems only
  }
}
```

`scripts/gen-plan-cases.ts` writes the file from `packages/project/src/plan.ts` and
`packages/project/test/plan-cases.test.ts` and `crates/ovs-project/tests/conformance_plan.rs` replay it. The ops themselves are not part of the contract, only the state they
lead to, item versions, markers and comments included: a plan names each item it moves in one `moveItem`, each clip it silences in one
`setItem`. Calls:

- `rippleDelete { items }`, `detachAudio { items }`, `duplicateItems { items }`; ids that are not there are passed over
- `closeGap { track, at }`: the empty place at frame `at` of that track; nothing when an item is there or none follows
- `insertGap { at, length, tracks? }` (`tracks` absent: every track that follows cuts, and the markers and comments)
- `placeClip { track, clip, mode: "insert" | "overwrite", linked? }` (`linked` absent: true): `packages/project/src/place.ts`, which has its rules
- `moveItems { items, delta, trackDelta, kind?, keepTracks? }` (`trackDelta` counts tracks of the item's kind in the
  file's order; `kind` absent: items of every kind change tracks)
- `pasteSettings { from, items, what, keys, at? }`: `from` copied as `copyItems` does (without what is linked to them), its
  parts `what` put on `items`; `at`: the playhead then, counted from the first copied one's start (`settings.ts`)
- `replaceClip { item, asset, linked?, from?, short? }`: the file put in the clip and in what is linked to it with the same
  file (`linked` false: not there); `said` is what the plan tells beside its ops (`replace.ts`)

The three ripples (`rippleDelete`, `closeGap`, `insertGap` without `tracks`) leave locked tracks and those with `ripple` false
as they are, but for a track the edit is made on. A clip on a `ripple: false` track that shares a `link` with one that goes,
or is its Subject-on-top copy or original (over any number of such steps; the one that starts nearest counts, on a tie the
first in the file), goes by the same frames when that place is free once all have gone; else it stays: `drifted`.

On the tracks that ripple, what belongs together (a `link`, a Subject-on-top copy and its original) goes or stays together, also
where its items begin on different frames (a sound that starts before its picture: a J cut). In a group without an item the
ripple is made on, the items on one track decide for the others, each for those that start nearest to it: a track the ripple is
made on before others, then a video track, then the first of the group in the file. A sound that starts in the gap or before it
with a picture that starts after it goes along, as far as what is before it on its track lets it; that room counts like any
other. Where `insertGap` would put an item that goes, or stays, with its partner on one that does not, it goes by its own
start: `drifted`. Of the ends of a gap (those of the deleted items), one that parts no such group and closes something is
taken, of these the one that closes most, then the earliest. When fewer frames close than were deleted on a video track with
items after them, that is a `collision` too, also without a `held`.

When a gap closes, captions on the tracks that ripple never hold it up: the frames that close are cut out of them (both ends
go where a marker there goes) by one `trimItem` of the end before the move, and one that is left with fewer than 6 frames is deleted. The items the
ripple is made on are not cut. `held` lists, in the file's order, every other track with less room than was to close:
`linked` where the item in the way shares a `link` with one the ripple is made on, or is its Subject-on-top copy or original,
and `tracks` for the rest.

`cut-cases.json` (`scripts/gen-cut-cases.ts`, from `packages/project/src/cut-range.ts`; replayed by `packages/project/test/cut-range.test.ts` and
`crates/ovs-project/tests/conformance_cut.rs`) holds `cutRanges`: `ranges` in frames and maybe `tracks` in, the state and
`stopped` out. The second halves of what is cut in two are `i-1`, `i-2`…, the last range first, each by track.

`detachAudio` may take the sound of assets with `kind` "video" and `hasAudio`. The sound goes on a track that is on solo when the
picture's is, and on one that is not when it is not; a new track gets `solo` too. New ids come from one counter per call,
`<prefix>-<n>` from 1, with the prefixes `i` (item), `l` (link) and `t` (track), made in this order: `detachAudio`, for each
clip in the sequence's order, link, item, then the track when it needs one; `duplicateItems` all items in the sequence's
order, then the links in the order they are first met, then tracks; `moveItems` tracks only. Tracks are made for video,
then sound, then captions. A new track is named `V<n>`, `A<n>`, `Captions` or `Captions <n>` (`n`: how many of its kind
there are then); a video track goes right after the last video track (first without one), the others to the end.

## `effects/headers.json`: effect header cases

```jsonc
{
  "name": "…",
  "page": "<!-- ovs-effect: {…} -->\n…",   // the page text; only its first line is the header
  "expect": { "header": EffectHeader }      // it parses, written back as Rust's serde writes it
          | { "error": "…" }                // it is refused with exactly this message
          | { "errorContains": ["…"] }      // it is refused; the message holds each part
}
```

`EffectHeader` is `{title, about, settings, alpha, ko?, i18n?}` with `alpha` always present, `ko` and each language of `i18n` (with `labels`, `{}` when
left out) only when given and not null, and each setting flat (`{name, label?, kind, min, max, default, step?,
options}`, `label` and `step` only when given and not null). `error` cases pin the checks (bounds, names, GLSL words,
kinds, Korean labels) word for word in both languages. `errorContains` cases are the ones where the Rust wording comes
from serde or serde_json (a missing or mistyped field, an unknown kind, text that is not JSON): the TS parser says the
same thing in their words, and the case pins the parts both share. Unlike the files above, no implementation writes
these expectations: `scripts/gen-effect-headers.mjs` holds them, written by hand from the Rust messages, and writes the
file (`node scripts/gen-effect-headers.mjs`). A key given twice in one object keeps the
last in both (Rust reads the text into a JSON value first, as `JSON.parse` does).

Where the two languages differ by nature, one rule is pinned for both:

- Spaces: Rust's whitespace (Unicode White_Space: U+0085 is one, U+FEFF is not) wherever the header is trimmed (the
  first line, after `<!--`, around the JSON, an empty title); only leading byte order marks are dropped.
- Numbers in messages are written as JavaScript's `String(n)` writes them (`0.5`, `1e+21`, `1e-7`).
- Korean label keys that JavaScript lists first whatever the text's order (array indices: `0`, or digits without a
  leading zero up to 4294967294) never name a setting: they are refused first, the smallest named. The other keys
  keep the text's order in both (serde_json is built with `preserve_order`).
- JSON nesting: serde_json reads at most 127 levels (the header object is the first); the TS parser refuses deeper
  too, as it refuses numbers out of range and lone surrogates (what `JSON.parse` takes and serde_json does not).
