import { z } from 'zod'

const int = z.number().int()
/**
 * I5: every id is a plain token. Ids become file names (sequences/<id>.json) and URL segments, so no path
 * separators, dots-only names or other characters that could escape a folder.
 */
export const ID_PATTERN = /^[A-Za-z0-9_-]{1,64}$/
export const IdSchema = z.string().regex(ID_PATTERN, 'ids must be 1-64 characters of A-Z a-z 0-9 _ -')
const frame = int.min(0)

export const TransformSchema = z.object({
  x: z.number(),
  y: z.number(),
  scale: z.number(),
  rotation: z.number(),
  opacity: z.number().min(0).max(1),
})
export type Transform = z.infer<typeof TransformSchema>
export const DEFAULT_TRANSFORM: Transform = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }

const itemBase = { id: IdSchema, start: frame, version: int.min(1) }

/** A clip's mask (VFX spec): a mask asset (white = keep) and how it is applied. */
export const MaskSchema = z.object({
  asset: z.string(),
  invert: z.boolean(),
  feather: z.number().min(0).max(50),
  grow: z.number().min(-20).max(20),
})
export type Mask = z.infer<typeof MaskSchema>

export const ClipItemSchema = z
  .object({
    ...itemBase,
    type: z.literal('clip'),
    asset: z.string(),
    in: int,
    out: int,
    volumeDb: z.number(),
    transform: TransformSchema,
    mask: MaskSchema.optional(),
    /** false: the clip's sound is left out (absent = on). */
    audio: z.boolean().optional(),
    /** The item this one was made as a copy of (Subject on top). */
    linkedTo: z.string().optional(),
  })
  .refine((c) => c.out > c.in, { message: 'clip out must be greater than in', path: ['out'] })

export const SceneItemSchema = z.object({
  ...itemBase,
  type: z.literal('scene'),
  src: z.string(),
  /** Frames into the scene the item starts at (absent = 0, its beginning): a trimmed or split scene keeps its place. */
  in: frame.optional(),
  duration: int.min(1),
  props: z.record(z.unknown()),
  transform: TransformSchema,
})

export const CaptionItemSchema = z.object({
  ...itemBase,
  type: z.literal('caption'),
  duration: int.min(1),
  text: z.string(),
  style: z.string().default('default'),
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

export const ItemSchema = z.union([ClipItemSchema, SceneItemSchema, CaptionItemSchema, SequenceItemSchema, BlurItemSchema])
export type ClipItem = z.infer<typeof ClipItemSchema>
export type SceneItem = z.infer<typeof SceneItemSchema>
export type CaptionItem = z.infer<typeof CaptionItemSchema>
export type SequenceItem = z.infer<typeof SequenceItemSchema>
export type BlurItem = z.infer<typeof BlurItemSchema>
export type Item = z.infer<typeof ItemSchema>

export const TrackSchema = z.object({
  id: IdSchema,
  kind: z.enum(['video', 'audio', 'caption']),
  name: z.string(),
  muted: z.boolean(),
  items: z.array(ItemSchema),
})
export type Track = z.infer<typeof TrackSchema>

export const MarkerSchema = z.object({
  id: IdSchema,
  at: frame,
  label: z.string(),
  kind: z.enum(['marker', 'chapter']),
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
})
export type Sequence = z.infer<typeof SequenceSchema>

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

export const ProjectSchema = z.object({
  schema: z.literal(1),
  id: IdSchema,
  name: z.string(),
  fps: z.number().positive(),
  width: int.min(1),
  height: int.min(1),
  sampleRate: int.min(1),
  mainSequence: IdSchema,
  sequenceIds: z.array(IdSchema),
  assets: z.record(AssetSchema),
  settings: z.object({ loudnessLufs: z.number() }),
  /** Look id -> pin. Absent on projects made before looks were pinned; written only when non-empty. */
  lookPins: z.record(LookPinSchema).optional(),
  /** Technique id -> pin. Written only when non-empty. */
  techniquePins: z.record(TechniquePinSchema).optional(),
  /** The style this project pins. Written only when set. */
  stylePin: StylePinSchema.optional(),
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

export function itemEnd(item: Item): number {
  switch (item.type) {
    case 'clip':
    case 'sequence':
      return item.start + (item.out - item.in)
    case 'scene':
    case 'caption':
    case 'blur':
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
