import { z } from 'zod'
import { BAND_DB, DUCK_BY, DUCK_FADE, FADER_DB } from './sound.js'
import { CURVE_POINTS_MAX, hasGrade, isLutPath } from './grade.js'
import { PICK_KEYS } from './pick.js'
import { DURATION_MAX, FRAME_LIMIT, clipLength, speedIssues } from './timemap.js'
import { wordsIssue } from './caption-words.js'

const int = z.number().int()
/**
 * I5: every id is a plain token. Ids become file names (sequences/<id>.json) and URL segments, so no path
 * separators, dots-only names or other characters that could escape a folder.
 */
export const ID_PATTERN = /^[A-Za-z0-9_-]{1,64}$/
export const IdSchema = z.string().regex(ID_PATTERN, 'ids must be 1-64 characters of A-Z a-z 0-9 _ -')
const frame = int.min(0)

/** One key of a keyframed number: strictly increasing integer frames, an optional ease into the next key. */
const HandleSchema = z.object({ x: z.number().min(0).max(1), v: z.number() })
export const KeySchema = z.object({
  f: int,
  v: z.number(),
  ease: z.enum(['linear', 'hold', 'in', 'out', 'inOut', 'bezier']).optional(),
  /** The handles of a `bezier` segment (keys.ts): `in` for the one that ends here, `out` for the one that starts here. */
  in: HandleSchema.optional(),
  out: HandleSchema.optional(),
})

const increasing = (ks: { f: number }[]) => ks.every((k, i) => i === 0 || k.f > (ks[i - 1] as { f: number }).f)

/** A number or `{ keys }` (non-empty, `f` strictly increasing, each `v` within min..max when given). */
export function keyedSchema(min?: number, max?: number) {
  let num = z.number()
  if (min !== undefined) num = num.min(min)
  if (max !== undefined) num = num.max(max)
  const keys = z
    .array(KeySchema.extend({ v: num }))
    .min(1)
    .refine(increasing, { message: 'keys must have strictly increasing frames' })
  return z.union([num, z.object({ keys })])
}

export const BLEND_MODES = ['normal', 'add', 'screen', 'multiply'] as const
export type Blend = (typeof BLEND_MODES)[number]

export const TransformSchema = z.object({
  x: keyedSchema(),
  y: keyedSchema(),
  scale: keyedSchema(),
  rotation: keyedSchema(),
  opacity: keyedSchema(0, 1),
  scaleX: keyedSchema().optional(),
  scaleY: keyedSchema().optional(),
  cropLeft: keyedSchema(0, 1).optional(),
  cropRight: keyedSchema(0, 1).optional(),
  cropTop: keyedSchema(0, 1).optional(),
  cropBottom: keyedSchema(0, 1).optional(),
  anchorX: keyedSchema().optional(),
  anchorY: keyedSchema().optional(),
  flipX: z.boolean().optional(),
  flipY: z.boolean().optional(),
  blend: z.enum(BLEND_MODES).optional(),
})
export type Transform = z.infer<typeof TransformSchema>
export const DEFAULT_TRANSFORM: Transform = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }

/** A curve: 2 to 16 points `[x, y]` in 0..1, from left to right. */
export const CurveSchema = z
  .array(z.tuple([z.number().min(0, 'curve points lie in 0..1').max(1, 'curve points lie in 0..1'), z.number().min(0, 'curve points lie in 0..1').max(1, 'curve points lie in 0..1')]))
  .min(2, 'a curve has 2 to 16 points')
  .max(CURVE_POINTS_MAX, 'a curve has 2 to 16 points')
  .refine((p) => p.every((q, i) => i === 0 || q[0] > p[i - 1]![0]), { message: 'curve points go from left to right' })

/** A clip's colour grade: exposure in stops, the others -1..1 with 0 neutral; then the wheels (lift, gamma, gain per
 *  channel, -1..1), the curves and a LUT with its strength (0..1, all of it when absent): grade.ts. With a `pick` all of
 *  it reaches only the picture's parts near that colour: pick.ts. */
export const ColorSchema = z.object({
  exposure: keyedSchema(-3, 3).optional(),
  contrast: keyedSchema(-1, 1).optional(),
  saturation: keyedSchema(-1, 1).optional(),
  temperature: keyedSchema(-1, 1).optional(),
  vibrance: keyedSchema(-1, 1).optional(),
  liftR: keyedSchema(-1, 1).optional(),
  liftG: keyedSchema(-1, 1).optional(),
  liftB: keyedSchema(-1, 1).optional(),
  gammaR: keyedSchema(-1, 1).optional(),
  gammaG: keyedSchema(-1, 1).optional(),
  gammaB: keyedSchema(-1, 1).optional(),
  gainR: keyedSchema(-1, 1).optional(),
  gainG: keyedSchema(-1, 1).optional(),
  gainB: keyedSchema(-1, 1).optional(),
  curve: CurveSchema.optional(),
  curveR: CurveSchema.optional(),
  curveG: CurveSchema.optional(),
  curveB: CurveSchema.optional(),
  lut: z.string().refine(isLutPath, { message: 'a LUT is a .cube file in luts/' }).optional(),
  lutStrength: keyedSchema(0, 1).optional(),
  pick: z.string().regex(/^#[0-9a-fA-F]{6}$/, 'a colour is #rrggbb').optional(),
  pickRange: keyedSchema(0, 1).optional(),
  pickEdge: keyedSchema(0, 1).optional(),
  pickInvert: z.boolean().optional(),
})
export type Color = z.infer<typeof ColorSchema>

export const PresetSettingsSchema = z.object({
  at: int,
  length: int.min(1),
  strength: z.number(),
  speed: z.number().optional(),
  seed: int.optional(),
  color: z.string().regex(/^#[0-9a-fA-F]{6}$/).optional(),
})

const keyList = z.array(KeySchema).refine(increasing, { message: 'keys must have strictly increasing frames' })

export const PRESET_EFFECTS = ['shake', 'zoomPunch', 'pushIn', 'flash'] as const

/** A transform preset in a clip's effects list; it writes its keys into its own channels. */
export const PresetEffectSchema = z.object({
  id: IdSchema,
  effect: z.enum(PRESET_EFFECTS),
  on: z.boolean(),
  settings: PresetSettingsSchema,
  channels: z.object({
    x: keyList.optional(),
    y: keyList.optional(),
    scale: keyList.optional(),
    wash: keyList.optional(),
  }),
})
export type PresetEffect = z.infer<typeof PresetEffectSchema>

/** A page effect's setting name: a GLSL-safe identifier; names starting `ovs_` are the runtime's own, and
 *  `__proto__`, `constructor`, `prototype` are refused too (props are a plain object in the page). */
export const EFFECT_SETTING_NAME = /^[A-Za-z_][A-Za-z0-9_]{0,39}$/

/** A page effect's setting on a clip: a number (keys in source frames, as every clip key), a colour or choice
 *  (text) or a toggle (flag). The page's header says which; a setting absent from the clip takes the header's default. */
export const SettingValueSchema = z.union([keyedSchema(), z.string(), z.boolean()])
export type SettingValue = z.infer<typeof SettingValueSchema>

const RESERVED_SETTING_NAMES = new Set(['__proto__', 'constructor', 'prototype'])
const settingName = z
  .string()
  .regex(EFFECT_SETTING_NAME, 'setting names are 1-40 characters of A-Z a-z 0-9 _ and do not start with a digit')
  .refine((n) => !n.startsWith('ovs_'), { message: 'setting names starting ovs_ are reserved' })
  .refine((n) => !RESERVED_SETTING_NAMES.has(n), { message: 'setting names __proto__, constructor and prototype are reserved' })

/** True when `p` is the project path of an effect page: one level under `effects/`, a file (`effects/<name>.html`) or a
 *  folder (`effects/<name>`, whose `index.html` is the page; never named by that `index.html`), with no `..`, `\`, `:`
 *  or control character anywhere, not `.` or empty, not ending in a dot or a space (Windows would drop them and name
 *  another file), and not a Windows device name (con, prn, aux, nul, com1-com9, lpt1-lpt9, any case, with or without
 *  an extension). Typed as such, so a preset (whose name has no `/`) is never taken for a page by the type checker
 *  either. The catalog, the preview and the render's page files take the same paths. The Rust `is_effect_path`. */
export function isEffectPath(p: string): p is `effects/${string}` {
  if (!p.startsWith('effects/') || p.includes('..') || /[\\:\p{Cc}]/u.test(p)) return false
  const name = p.slice('effects/'.length)
  return !name.includes('/') && name !== '' && name !== '.' && !/[. ]$/.test(name) && !isDeviceName(name)
}

/** True when Windows takes file name `part` for a device: con, prn, aux, nul, com1-com9 or lpt1-lpt9 (any case)
 *  before its first dot, so `nul.html` and `CON` alike. The Rust `is_device_name`. */
export function isDeviceName(part: string): boolean {
  return /^(con|prn|aux|nul|com[1-9]|lpt[1-9])$/i.test(part.split('.')[0]!.trimEnd())
}

const effectPath = z.string().refine(isEffectPath, {
  message: "an effect page is one level under effects/: effects/<name>.html, or effects/<name> for a folder whose index.html is the page (no deeper path, not the folder's index.html); without .., \\, :, control characters, a name ending in a dot or space, or a Windows device name (con, prn, aux, nul, com1-9, lpt1-9)",
})

/** An HTML effect page on a clip (stage 3): `effect` is its project path, so it always contains `/`. */
export const PageEffectSchema = z.object({
  id: IdSchema,
  effect: effectPath,
  on: z.boolean(),
  settings: z.record(settingName, SettingValueSchema),
})
export type PageEffect = z.infer<typeof PageEffectSchema>

/** One entry of a clip's effects list: a built-in preset or an effect page. */
export const ClipEffectSchema = z.union([PresetEffectSchema, PageEffectSchema])
export type ClipEffect = PresetEffect | PageEffect

/** A page effect names a project path (it contains `/`); a preset names one of PRESET_EFFECTS. */
export function isPageEffect(e: ClipEffect): e is PageEffect {
  return e.effect.includes('/')
}

const itemBase = { id: IdSchema, start: frame, version: int.min(1) }

// ---- transitions and fades (cuts.ts) ----
/** The transitions OVS draws itself; any other kind is a transition page's path. */
export const TRANSITION_KINDS = ['dissolve', 'dip', 'push', 'wipe', 'zoom', 'whip'] as const
export type TransitionKind = (typeof TRANSITION_KINDS)[number]

/** The longest transition or fade, in frames. */
export const CUT_LENGTH_MAX = 100000
const cutLength = int.min(1).max(CUT_LENGTH_MAX)

/** The transition on the cut at an item's end. It plays while item `to` starts exactly there on the same track; otherwise
 *  it waits. `align`: absent = centred on the cut, `start` = starts at it, `end` = ends at it. `sound: false`: the sound
 *  cuts hard (absent = it crossfades). A setting left out has its kind's default. */
export const TransitionSchema = z.object({
  to: IdSchema,
  kind: z.string().refine((k) => (TRANSITION_KINDS as readonly string[]).includes(k) || isEffectPath(k), {
    message: `a transition is one of ${TRANSITION_KINDS.join(', ')}, or a transition page's path (effects/<name>.html)`,
  }),
  length: cutLength,
  align: z.enum(['start', 'end']).optional(),
  sound: z.literal(false).optional(),
  settings: z.record(settingName, z.union([z.number(), z.string(), z.boolean()])).optional(),
})
export type Transition = z.infer<typeof TransitionSchema>

/** What a clip or a scene may carry about its edges: `fadeIn` and `fadeOut` in frames (picture and sound). */
const edges = { transition: TransitionSchema.optional(), fadeIn: cutLength.optional(), fadeOut: cutLength.optional() }
// ---- end of transitions and fades ----

/** A clip's mask (VFX spec): a mask asset (white = keep) and how it is applied. */
export const MaskSchema = z.object({
  asset: z.string(),
  invert: z.boolean(),
  feather: z.number().min(0).max(50),
  grow: z.number().min(-20).max(20),
})
export type Mask = z.infer<typeof MaskSchema>

const band = z.number().min(BAND_DB.min).max(BAND_DB.max).optional()
const amount = z.number().min(0).max(1).optional()
/** A clip's own sound: pan, three bands in decibels, how much of each voice tool (0..1), and how much of it is a model's
 *  cleaned sound (`oneVoice`: of the main voice alone). */
export const ClipSoundSchema = z.object({ pan: z.number().min(-1).max(1).optional(), low: band, mid: band, high: band, even: amount, clarity: amount, denoise: amount, clean: amount, oneVoice: z.literal(true).optional() })
/** A clip's chroma key (chroma.ts): the colour taken out, how far from it still counts, how soft the edge is and how
 *  much of the colour's cast is taken off what stays. The last three are 0..1. */
export const ChromaSchema = z.object({
  color: z.string().regex(/^#[0-9a-fA-F]{6}$/, 'a colour is #rrggbb'),
  range: z.number().min(0).max(1),
  edge: z.number().min(0).max(1),
  spill: z.number().min(0).max(1),
})
export type Chroma = z.infer<typeof ChromaSchema>

/** A steadied clip: how much of the camera's shake is taken out (0..1), and how much larger the picture is shown so that
 *  its moved edges stay out of the frame (worked out when the amount is set). The render and the preview's steadied
 *  proxy work it out from the file's own moves (Rust `ovs_media::track::steady`). */
export const SteadySchema = z.object({ amount: z.number().min(0).max(1), zoom: z.number().min(1).max(2) })
export type Steady = z.infer<typeof SteadySchema>

export const SHAPE_KINDS = ['rect', 'ellipse', 'pen'] as const
export const SHAPES_MAX = 8
const vec2 = z.object({ x: z.number(), y: z.number() })
/** A pen shape's point in shares of the shape's box from its middle (-0.5..0.5 inside it), with its curve handles as
 *  offsets from it. */
const ShapePointSchema = vec2.extend({ in: vec2.optional(), out: vec2.optional() })
export type ShapePoint = z.infer<typeof ShapePointSchema>
/** A drawn mask: what lies in it is kept (`invert`: taken away). In project pixels from the middle of the frame, as the
 *  item lies before its own transform, which carries its shapes with it; each number can have keys. */
export const ShapeSchema = z
  .object({
    id: IdSchema,
    kind: z.enum(SHAPE_KINDS),
    x: keyedSchema(),
    y: keyedSchema(),
    w: keyedSchema(0),
    h: keyedSchema(0),
    /** Degrees, clockwise. */
    rotation: keyedSchema().optional(),
    /** How soft the edge is, in project pixels. */
    feather: keyedSchema(0, 1000).optional(),
    invert: z.literal(true).optional(),
    points: z.array(ShapePointSchema).min(3).max(200).optional(),
  })
  .refine((s) => (s.kind === 'pen') === (s.points !== undefined), { message: 'a pen shape has points, no other has', path: ['points'] })
export type Shape = z.infer<typeof ShapeSchema>
const shapes = z
  .array(ShapeSchema)
  .min(1)
  .max(SHAPES_MAX)
  .refine((ss) => new Set(ss.map((s) => s.id)).size === ss.length, { message: 'shape ids must be unique' })

export const ClipItemSchema = z
  .object({
    ...itemBase,
    type: z.literal('clip'),
    asset: z.string(),
    in: int,
    out: int,
    volumeDb: keyedSchema(),
    transform: TransformSchema,
    color: ColorSchema.optional(),
    effects: z
      .array(ClipEffectSchema)
      .refine((es) => new Set(es.map((e) => e.id)).size === es.length, { message: 'effect ids must be unique' })
      .optional(),
    mask: MaskSchema.optional(),
    chroma: ChromaSchema.optional(),
    steady: SteadySchema.optional(),
    /** Drawn masks (at least one). */
    shapes: shapes.optional(),
    /** false: the clip's sound is left out (absent = on). */
    audio: z.boolean().optional(),
    /** The clip's own sound settings (sound.ts). */
    sound: ClipSoundSchema.optional(),
    /** The beats of its music are marked on it, for other clips to catch on (absent: they are not). */
    beats: z.literal(true).optional(),
    /** The item this one was made as a copy of (Subject on top). */
    linkedTo: z.string().optional(),
    /** The same id on clips that belong together (a picture and its detached sound). */
    link: z.string().min(1).optional(),
    /** Clip speed (stage 2; timemap.ts): the speed (keys in speed frames), the source frame where the map starts,
     *  the speed frames before the clip's first frame (absent = 0) and the clip's length on the timeline. `speed`,
     *  `speedFrom` and `duration` come together; `in`/`out` are then the source range the clip shows. */
    speed: keyedSchema().optional(),
    speedFrom: frame.max(FRAME_LIMIT).optional(),
    speedCut: int.min(-FRAME_LIMIT).max(FRAME_LIMIT).optional(),
    duration: int.min(1).max(DURATION_MAX).optional(),
    /** Where it plays slowly it shows the frames in between, not each one again (only with `speed`). */
    smooth: z.literal(true).optional(),
    ...edges,
    /** Fades of its sound alone, in frames: a frame at a join made by a cut at words, so that it makes no click. */
    soundFadeIn: cutLength.optional(),
    soundFadeOut: cutLength.optional(),
  })
  .refine((c) => c.out > c.in, { message: 'clip out must be greater than in', path: ['out'] })
  .superRefine((c, ctx) => {
    if (c.speed !== undefined) for (const i of speedIssues(c.speed)) ctx.addIssue({ code: 'custom', path: ['speed', ...i.path], message: i.message })
    if (c.speed !== undefined || c.speedFrom !== undefined || c.duration !== undefined)
      for (const k of ['speed', 'speedFrom', 'duration'] as const)
        if (c[k] === undefined) ctx.addIssue({ code: 'custom', path: [k], message: 'speed, speedFrom and duration are set together' })
    if (c.speedCut !== undefined && c.speed === undefined) ctx.addIssue({ code: 'custom', path: ['speedCut'], message: 'speedCut needs speed' })
    if (c.smooth !== undefined && c.speed === undefined) ctx.addIssue({ code: 'custom', path: ['smooth'], message: 'smooth needs speed' })
  })

export const SceneItemSchema = z.object({
  ...itemBase,
  type: z.literal('scene'),
  src: z.string(),
  /** Frames into the scene the item starts at (absent = 0, its beginning): a trimmed or split scene keeps its place. */
  in: frame.optional(),
  duration: int.min(1),
  props: z.record(z.unknown()),
  transform: TransformSchema,
  ...edges,
  shapes: shapes.optional(),
})

/** More words than this are no caption. */
export const WORDS_MAX = 5000

/** A colour a person picked. */
const lookColor = z.string().regex(/^#[0-9a-fA-F]{6}$/, 'a colour is #rrggbb')

/**
 * How captions are drawn: on a caption track for all its lines, on a line for itself, the line's fields over the
 * track's (`lookOf`). Lengths are project pixels. A caption with no look at all is drawn as it always was (the render's
 * plain text); `{}` is a look with every field at its default (packages/scene/src/caption.ts holds the defaults and the
 * one drawing the preview and the render share).
 */
export const CaptionLookSchema = z.object({
  /** A font family of this computer. */
  font: z.string().min(1).max(80).regex(/^[^"'\\;{}<>]*$/, 'a font is the name of a font family').optional(),
  size: int.min(8).max(400).optional(),
  weight: int.min(100).max(900).optional(),
  color: lookColor.optional(),
  /** The outline's width; 0 = none. */
  outline: int.min(0).max(40).optional(),
  outlineColor: lookColor.optional(),
  /** The box behind the words, and how solid it is in percent; 0 = none. */
  background: lookColor.optional(),
  backgroundOpacity: int.min(0).max(100).optional(),
  shadow: z.boolean().optional(),
  place: z.enum(['top', 'middle', 'bottom']).optional(),
  /** Moved from its place, right and down. */
  dx: int.min(-8000).max(8000).optional(),
  dy: int.min(-8000).max(8000).optional(),
  /** The widest a line gets before it wraps, in percent of the picture. */
  width: int.min(10).max(100).optional(),
  align: z.enum(['left', 'center', 'right']).optional(),
  /** How the word being said stands out (it needs the words' times), and its colour or its box's. */
  spoken: z.enum(['none', 'color', 'box', 'size']).optional(),
  spokenColor: lookColor.optional(),
  /** Each word appears when it is said. */
  reveal: z.boolean().optional(),
})
export type CaptionLook = z.infer<typeof CaptionLookSchema>

/** The look a line is drawn with: its own over its track's; undefined when neither has one. */
export function lookOf(track: { look?: CaptionLook | undefined }, item: { look?: CaptionLook | undefined }): CaptionLook | undefined {
  return track.look || item.look ? { ...track.look, ...item.look } : undefined
}

export const CaptionItemSchema = z
  .object({
    ...itemBase,
    type: z.literal('caption'),
    duration: int.min(1),
    text: z.string(),
    style: z.string().default('default'),
    look: CaptionLookSchema.optional(),
    /** Its words with their times (caption-words.ts): pieces of the text, frames from the caption's start. */
    words: z.array(z.object({ text: z.string(), start: int, end: int })).min(1).max(WORDS_MAX).optional(),
    /** The file (asset id) a speech model heard this line in; gone once somebody changes the line (ops.ts). */
    heard: z.string().optional(),
  })
  .superRefine((c, ctx) => {
    const issue = c.words ? wordsIssue(c.words, c.text) : null
    if (issue) ctx.addIssue({ code: 'custom', path: ['words'], message: issue })
  })

export const SequenceItemSchema = z
  .object({
    ...itemBase,
    type: z.literal('sequence'),
    sequence: z.string(),
    in: int,
    out: int,
  })
  .refine((c) => c.out > c.in, { message: 'sequence out must be greater than in', path: ['out'] })

/** A rectangle of the frame in project pixels (top left = 0, 0). */
export const BlurRegionSchema = z.object({ x: z.number(), y: z.number(), w: z.number().min(1), h: z.number().min(1) })
export type BlurRegion = z.infer<typeof BlurRegionSchema>

/** Blurs or pixelates a rectangle of what is beneath it in the picture, for its time range (video tracks only). */
export const BlurItemSchema = z.object({
  ...itemBase,
  type: z.literal('blur'),
  duration: int.min(1),
  region: BlurRegionSchema,
  kind: z.enum(['blur', 'pixelate']),
  /** Blur radius or block size, in project pixels. */
  strength: z.number().min(1).max(100),
})

/** An adjustment clip: its colour and its built-in effects change the picture beneath it, all of it, for its time range
 *  (video tracks only). It has no picture of its own. */
export const AdjustmentItemSchema = z.object({
  ...itemBase,
  type: z.literal('adjustment'),
  duration: int.min(1),
  /** The key time of its first frame (absent = 0): its keys keep their place when its start is trimmed or it is split. */
  in: int.optional(),
  color: ColorSchema.optional(),
  effects: z
    .array(PresetEffectSchema)
    .refine((es) => new Set(es.map((e) => e.id)).size === es.length, { message: 'effect ids must be unique' })
    .optional(),
  shapes: shapes.optional(),
})

export const ItemSchema = z.union([ClipItemSchema, SceneItemSchema, CaptionItemSchema, SequenceItemSchema, BlurItemSchema, AdjustmentItemSchema])
export type ClipItem = z.infer<typeof ClipItemSchema>
export type SceneItem = z.infer<typeof SceneItemSchema>
export type CaptionItem = z.infer<typeof CaptionItemSchema>
export type SequenceItem = z.infer<typeof SequenceItemSchema>
export type BlurItem = z.infer<typeof BlurItemSchema>
export type AdjustmentItem = z.infer<typeof AdjustmentItemSchema>
export type Item = z.infer<typeof ItemSchema>

/** A colour a person gave a track or a marker. */
const labelColor = z.string().regex(/^#[0-9a-fA-F]{6}$/, 'a colour is #rrggbb')

export const TRACK_HEIGHT = { min: 24, max: 200 } as const

/** `locked` and `solo` are written only when true, `ripple` only when false, `height`, `color` and `group` only when set. */
const faderDb = z.number().min(FADER_DB.min).max(FADER_DB.max)

export const DuckSchema = z.object({
  by: z.number().min(DUCK_BY.min).max(DUCK_BY.max),
  fade: z.number().min(DUCK_FADE.min).max(DUCK_FADE.max),
  under: z.array(IdSchema).min(1).optional(),
})

export const TrackSchema = z.object({
  id: IdSchema,
  kind: z.enum(['video', 'audio', 'caption']),
  name: z.string(),
  muted: z.boolean(),
  /** Its items cannot be edited until it is unlocked. */
  locked: z.literal(true).optional(),
  /** With a solo track in a sequence, only the sound of its solo tracks is heard (pictures are not affected). */
  solo: z.literal(true).optional(),
  /** "Follow cuts" is off: a ripple made on another track neither moves this one nor is held up by it (plan.ts). */
  ripple: z.literal(false).optional(),
  /** Its row's height in the timeline, in pixels. */
  height: int.min(TRACK_HEIGHT.min).max(TRACK_HEIGHT.max).optional(),
  color: labelColor.optional(),
  /** The name of the group it is folded in. */
  group: z.string().min(1).max(60).optional(),
  /** Its strip in the mixer (sound.ts): decibels, and -1 (left) to 1 (right). Absent at 0. */
  volumeDb: faderDb.optional(),
  pan: z.number().min(-1).max(1).optional(),
  /** It steps back while other tracks speak (sound.ts). Absent: it does not. */
  duck: DuckSchema.optional(),
  /** A caption track's look, for all its lines. */
  look: CaptionLookSchema.optional(),
  items: z.array(ItemSchema),
})
export type Track = z.infer<typeof TrackSchema>

/** Whether a track's sound is heard in its sequence (`tracks`): not muted, and solo when any track there is. A sequence
 *  item's track also silences what is nested in it. The preview, the render and the timeline follow this one rule. */
export function trackHeard(tracks: readonly Track[], track: Track): boolean {
  return !track.muted && (track.solo === true || !tracks.some((t) => t.solo))
}

export const MarkerSchema = z.object({
  id: IdSchema,
  at: frame,
  label: z.string(),
  kind: z.enum(['marker', 'chapter']),
  color: labelColor.optional(),
})
export type Marker = z.infer<typeof MarkerSchema>

export const CommentSchema = z.object({
  id: IdSchema,
  at: frame,
  region: z.object({ x: z.number(), y: z.number(), w: z.number(), h: z.number() }).nullable(),
  drawing: z.string().nullable(),
  itemIds: z.array(z.string()),
  text: z.string(),
  screenshot: z.string().nullable(),
  author: z.string(),
  status: z.enum(['pending', 'sent', 'resolved']),
  resolution: z.string().nullable(),
  createdAt: z.string(),
})
export type Comment = z.infer<typeof CommentSchema>

export const SequenceSchema = z.object({
  id: IdSchema,
  name: z.string(),
  tracks: z.array(TrackSchema),
  markers: z.array(MarkerSchema),
  comments: z.array(CommentSchema),
  /** The master fader of its mixer, in decibels. Absent at 0. */
  masterDb: faderDb.optional(),
  /** Its own size, where it is not the project's (a vertical version beside the film). Absent: the project's. */
  size: z.object({ width: int.min(1), height: int.min(1) }).optional(),
})
export type Sequence = z.infer<typeof SequenceSchema>

/** From where to where of a file, in seconds: `out` is where the first frame after the part begins. */
export const MarksSchema = z.object({ in: z.number().min(0), out: z.number().positive() }).refine((m) => m.out > m.in, { message: 'out must be after in', path: ['out'] })
export type Marks = z.infer<typeof MarksSchema>
/** The marked part in frames, of a file with `length` of them; null when nothing of it is in the file. */
export function markedPart(marks: Marks | undefined, fps: number, length: number): { in: number; out: number } | null {
  if (!marks) return null
  const [from, to] = [Math.round(marks.in * fps), Math.min(length, Math.round(marks.out * fps))]
  return to > from ? { in: from, out: to } : null
}

export const AssetSchema = z.object({
  id: IdSchema,
  path: z.string(),
  kind: z.enum(['video', 'audio', 'image']),
  durationFrames: int.min(0),
  srcFps: z.number().nullable(),
  width: z.number().nullable(),
  height: z.number().nullable(),
  hasAudio: z.boolean(),
  vfr: z.boolean(),
  proxy: z.string().nullable(),
  missing: z.boolean().optional(),
  meta: z.record(z.unknown()),
  /** "mask" for a mask asset; `of` its source; the source seconds it covers. */
  role: z.string().optional(),
  of: z.string().optional(),
  maskFromSec: z.number().optional(),
  maskToSec: z.number().optional(),
  /** The picture carries transparency. */
  alpha: z.boolean().optional(),
  /** The part of the file that is meant when it is put on a timeline (seconds of it); absent: all of it. */
  marks: MarksSchema.optional(),
})
export type Asset = z.infer<typeof AssetSchema>

/** What a project pinned of a look the first time it used it. */
export const LookPinSchema = z.object({
  version: int.min(1),
  familyVersion: z.string().optional(),
  /** Part -> variant the family ran with. */
  variants: z.record(z.string()).optional(),
})
export type LookPin = z.infer<typeof LookPinSchema>

/** One model of a pinned technique: its family version and variants. */
export const TechniqueModelPinSchema = z.object({
  familyVersion: z.string().optional(),
  /** Part -> variant. */
  variants: z.record(z.string()).optional(),
})
export type TechniqueModelPin = z.infer<typeof TechniqueModelPinSchema>

/** What a project pinned of a technique: its version and the models it runs with. */
export const TechniquePinSchema = z.object({
  version: int.min(1),
  models: z.record(TechniqueModelPinSchema),
})
export type TechniquePin = z.infer<typeof TechniquePinSchema>

/** The one style a project is made in, at the version it was pinned. */
export const StylePinSchema = z.object({
  id: z.string().min(1),
  version: int.min(1),
})
export type StylePin = z.infer<typeof StylePinSchema>

/** The longest name of a media folder. */
export const BIN_NAME_MAX = 60
/** A folder of the media library (bins.ts). A file is in one at most. An id the project has no file for is kept: undoing
 *  its removal brings it back here. */
export const BinSchema = z.object({ id: IdSchema, name: z.string().min(1).max(BIN_NAME_MAX), assets: z.array(IdSchema) })
export type Bin = z.infer<typeof BinSchema>

/** The project file's version: 1 when the project uses nothing of stage 1 (keyed numbers, colour, effects, width/height
 *  scale, crop, anchor, flip, blend) or clip speed, so it stays byte-identical and opens in OVS 0.1.5 and older; 2 when
 *  it does; 3 when it uses anything of the pro editor (`proSequence`), from which on OVS reads 3. An older OVS refuses
 *  what it cannot read instead of dropping those fields on its next save. */
export const SCHEMA_VERSIONS = [1, 2, 3] as const

export const ProjectSchema = z.object({
  schema: z.union([z.literal(1), z.literal(2), z.literal(3)]),
  id: IdSchema,
  name: z.string(),
  fps: z.number().positive(),
  width: int.min(1),
  height: int.min(1),
  sampleRate: int.min(1),
  mainSequence: IdSchema,
  sequenceIds: z.array(IdSchema),
  assets: z.record(AssetSchema),
  /** How loud the export is (LUFS; sound.ts `exportLoudness`); with `asMixed` as loud as the mix is. */
  settings: z.object({ loudnessLufs: z.number(), asMixed: z.literal(true).optional() }),
  /** Look id -> pin. Absent on projects made before looks were pinned; written only when non-empty. */
  lookPins: z.record(LookPinSchema).optional(),
  /** Technique id -> pin. Written only when non-empty. */
  techniquePins: z.record(TechniquePinSchema).optional(),
  /** The style this project pins. Written only when set. */
  stylePin: StylePinSchema.optional(),
  /** The media library's folders. Written only when there are any. */
  bins: z.array(BinSchema).min(1).optional(),
})
  // An explicit empty map is dropped, so it is written back as absent (as the Rust side does).
  .transform((p): typeof p => {
    const dropLooks = p.lookPins && Object.keys(p.lookPins).length === 0
    const dropTechniques = p.techniquePins && Object.keys(p.techniquePins).length === 0
    if (dropLooks || dropTechniques) {
      const { lookPins, techniquePins, ...rest } = p
      return { ...rest, ...(dropLooks ? {} : { lookPins }), ...(dropTechniques ? {} : { techniquePins }) }
    }
    return p
  })
export type Project = z.infer<typeof ProjectSchema>

/** Whether a sequence uses the sound tools: a level, a pan or the ducking of a track, the master, a clip's own sound settings. */
function usesSound(s: Sequence): boolean {
  return s.masterDb !== undefined || s.tracks.some((t) => t.volumeDb !== undefined || t.pan !== undefined || t.duck !== undefined || t.items.some((i) => i.type === 'clip' && (i.sound !== undefined || i.beats !== undefined)))
}

/** Whether an item uses something only version 3 holds: every new field or kind of the pro editor belongs here. The
 *  Rust `pro_item`. */
function proItem(it: Item): boolean {
  if (it.type === 'adjustment') return true
  if ((it.type === 'clip' || it.type === 'scene') && (it.transition !== undefined || it.fadeIn !== undefined || it.fadeOut !== undefined)) return true
  if (it.type === 'clip' && it.color && (hasGrade(it.color) || PICK_KEYS.some((k) => it.color![k] !== undefined))) return true
  if (it.type === 'clip' && (it.chroma !== undefined || it.steady !== undefined || it.smooth !== undefined)) return true
  if (it.type === 'clip' && (it.soundFadeIn !== undefined || it.soundFadeOut !== undefined)) return true
  if ((it.type === 'clip' || it.type === 'scene') && it.shapes !== undefined) return true
  if (it.type === 'caption' && (it.look !== undefined || it.words !== undefined || it.heard !== undefined)) return true
  // A curve with handles, wherever the item keeps its keys.
  return JSON.stringify(it).includes('"ease":"bezier"')
}
/** The same for a whole sequence. The Rust `pro_sequence`. */
const proSequence = (s: Sequence): boolean => s.size !== undefined || usesSound(s) || s.tracks.some((t) => t.look !== undefined || t.items.some(proItem))

/** The version a project with these sequences is written with (see SCHEMA_VERSIONS). The Rust `schema_version`. */
export function schemaVersion(sequences: Iterable<Sequence>): 1 | 2 | 3 {
  sequences = [...sequences]
  if ([...sequences].some(proSequence)) return 3
  const usesTransform = (t: Transform) =>
    [t.x, t.y, t.scale, t.rotation, t.opacity].some((v) => typeof v !== 'number') ||
    (['scaleX', 'scaleY', 'cropLeft', 'cropRight', 'cropTop', 'cropBottom', 'anchorX', 'anchorY', 'flipX', 'flipY', 'blend'] as const).some((k) => t[k] !== undefined)
  for (const seq of sequences) {
    for (const track of seq.tracks) {
      for (const it of track.items) {
        if (it.type === 'clip' && (usesTransform(it.transform) || typeof it.volumeDb !== 'number' || it.color !== undefined || it.effects !== undefined)) return 2
        if (it.type === 'clip' && (it.speed !== undefined || it.speedFrom !== undefined || it.speedCut !== undefined || it.duration !== undefined)) return 2
        if (it.type === 'scene' && usesTransform(it.transform)) return 2
      }
    }
  }
  return 1
}

/** The size of the picture of a sequence: its own, else the project's. The Rust `frame_of`. */
export const frameOf = (p: Pick<Project, 'width' | 'height'>, s: Pick<Sequence, 'size'> | undefined): { width: number; height: number } => s?.size ?? { width: p.width, height: p.height }

/** `p` as sequence `s` is shown and exported: with its size for the project's. */
export function projectAs(p: Project, s: Pick<Sequence, 'size'> | undefined): Project {
  const { width, height } = frameOf(p, s)
  return width === p.width && height === p.height ? p : { ...p, width, height }
}

export function itemEnd(item: Item): number {
  switch (item.type) {
    case 'clip':
      return item.start + clipLength(item)
    case 'sequence':
      return item.start + (item.out - item.in)
    case 'scene':
    case 'caption':
    case 'blur':
    case 'adjustment':
      return item.start + item.duration
  }
}

export function newId(prefix: string): string {
  let s = ''
  while (s.length < 8) s += Math.floor(Math.random() * 36).toString(36)
  return prefix + s
}

export function createProject(
  name: string,
  opts: Partial<{ fps: number; width: number; height: number }> = {},
): { project: Project; sequence: Sequence } {
  const sequence: Sequence = {
    id: newId('q'),
    name: 'Main',
    tracks: [
      { id: newId('t'), kind: 'video', name: 'V1', muted: false, items: [] },
      { id: newId('t'), kind: 'audio', name: 'A1', muted: false, items: [] },
      { id: newId('t'), kind: 'caption', name: 'CC', muted: false, items: [] },
    ],
    markers: [],
    comments: [],
  }
  const project: Project = {
    schema: 1,
    id: newId('p'),
    name,
    fps: opts.fps ?? 30,
    width: opts.width ?? 1920,
    height: opts.height ?? 1080,
    sampleRate: 48000,
    mainSequence: sequence.id,
    sequenceIds: [sequence.id],
    assets: {},
    settings: { loudnessLufs: -14 },
  }
  return { project, sequence }
}
