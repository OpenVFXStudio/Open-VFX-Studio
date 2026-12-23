// The project's own size and frame rate: the shapes offered, and the one request that changes them.
import { SIDE, type Op } from '@ovs/project'
import { api } from '../api'
import { plainError } from '../errors'
import { t } from '../i18n'
import { HUMAN, useStudio, type StudioState } from '../store'

export type Size = { width: number; height: number }

/** The shapes offered, by the name everyone uses. 21:9 is what screens and films sold as such have (64:27). */
export const SHAPES = [
  { id: '16:9', w: 16, h: 9 },
  { id: '9:16', w: 9, h: 16 },
  { id: '1:1', w: 1, h: 1 },
  { id: '4:5', w: 4, h: 5 },
  { id: '21:9', w: 64, h: 27 },
] as const
export type Shape = (typeof SHAPES)[number]

export const RATES = [24, 25, 30, 50, 60]

/** A typed side: a whole number of pixels from 16 to 8192, else null (as in New project). */
export const pixels = (v: string): number | null => {
  const n = Number(v)
  return v.trim() !== '' && Number.isInteger(n) && n >= SIDE.min && n <= SIDE.max ? n : null
}

const even = (v: number): number => Math.max(SIDE.min, Math.min(SIDE.max, Math.round(v / 2) * 2))

/** `shape` with the short side the project has: 1920x1080 as 9:16 is 1080x1920. */
export function inShape(shape: Shape, now: Size): Size {
  const short = Math.min(now.width, now.height)
  return shape.w >= shape.h ? { width: even((short * shape.w) / shape.h), height: short } : { width: short, height: even((short * shape.h) / shape.w) }
}

/** The shape a size has, give or take a hundredth (854x480 is 16:9; 2520x1080 and 3440x1440 are 21:9), or null. */
export function shapeOf(s: Size): Shape | null {
  const r = s.width / s.height
  return SHAPES.find((x) => Math.abs(r / (x.w / x.h) - 1) < (x.id === '21:9' ? 0.02 : 0.01)) ?? null
}

/** With several timelines a size is that of the open one (and of those it lies in or holds): the others keep theirs. */
export function sizeOps(patch: Partial<Size & { fps: number }>, s: Pick<StudioState, 'project' | 'currentSequence'>): Op[] {
  const { fps, ...size } = patch
  if ((s.project?.sequenceIds ?? []).length < 2 || !s.currentSequence || Object.keys(size).length === 0) return [{ op: 'setProject', patch }]
  const { width, height } = { ...s.project!, ...size }
  return [...(fps === undefined ? [] : [{ op: 'setProject', patch: { fps } } satisfies Op]), { op: 'setSequence', sequence: s.currentSequence, patch: { size: { width, height } } }]
}

/** Changes them, as one undo step. Not applied here first, as other edits are: the core adds the size that videos stored
 *  on their side are shown at, and everything comes back with its event. */
export async function changeProject(patch: Partial<Size & { fps: number }>): Promise<void> {
  const { sendHeld } = useStudio.getState()
  await sendHeld()
  try {
    const s = useStudio.getState()
    const ops = sizeOps(patch, s)
    const own = ops.some((o) => o.op === 'setSequence') && s.sequences.get(s.currentSequence ?? '')
    await api.post('/api/ops', { actor: HUMAN, ops, ...(own ? { description: `Size of timeline ${own.name}` } : {}) })
  } catch (e) {
    useStudio.getState().showToast(t().store.editFailed(plainError(e, t())))
  }
}
