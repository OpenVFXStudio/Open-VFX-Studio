// The project's timelines (sequences in code): their names, which is open, and making, copying, renaming, deleting and
// opening them. The core does the work (/api/timelines); the store follows what it says is open.
import { frameOf, type Sequence } from '@ovs/project'
import { api, ApiError } from '../api'
import { plainError } from '../errors'
import { t, type Messages } from '../i18n'
import { agentBusy, HUMAN, useStudio, type StudioState } from '../store'
import { canReframe, findPerson } from '../track/reframe'
import { askConfirm } from '../ui/ConfirmDialog'
import { inShape, type Shape } from '../workspace/projectSize'

type Of = Pick<StudioState, 'project' | 'sequences'>

/** In the project's order. */
export const timelinesOf = (s: Of): Sequence[] => (s.project?.sequenceIds ?? []).flatMap((id) => s.sequences.get(id) ?? [])

/** Its name as people read it: the first one of every project is stored as Main. */
export const timelineName = (q: Pick<Sequence, 'name'>, m: Messages = t()): string => (q.name === 'Main' ? m.timelines.main : q.name)

/** The open one's name when there are several: with one there is nothing to tell apart. */
export function severalNamed(s: Of & Pick<StudioState, 'currentSequence'>): string | undefined {
  const open = (s.project?.sequenceIds ?? []).length > 1 ? s.sequences.get(s.currentSequence ?? '') : undefined
  return open && timelineName(open)
}

/** Where timeline `id` lies as a clip: the timelines that hold it. */
export const heldBy = (s: Of, id: string): Sequence[] => timelinesOf(s).filter((q) => q.tracks.some((x) => x.items.some((i) => i.type === 'sequence' && i.sequence === id)))

/** `Timeline 2`, or the next number no timeline has. */
export function freeName(all: readonly Sequence[], m: Messages = t()): string {
  for (let n = 2; ; n++) if (!all.some((q) => q.name === m.timelines.named(n))) return m.timelines.named(n)
}

/** `Main copy`, `Main copy 2`… */
export function copyName(all: readonly Sequence[], of: Sequence, m: Messages = t()): string {
  return freeOf(all, m.timelines.copyOf(timelineName(of, m)))
}

function freeOf(all: readonly Sequence[], name: string): string {
  for (let n = 1; ; n++) {
    const tried = n === 1 ? name : `${name} ${n}`
    if (!all.some((q) => q.name === tried)) return tried
  }
}

/** The core says which one is open after it (the `timeline` event), so nothing is shown here before that. Answers the
 *  timeline it was about, or null when it was refused. */
async function change(body: Record<string, unknown>): Promise<string | null> {
  const st = useStudio.getState()
  // Edits on their way are of the timeline as it is.
  await st.sendHeld()
  try {
    return (await api.post<{ timeline?: string } | null>('/api/timelines', { ...body, actor: HUMAN }))?.timeline ?? ''
  } catch (e) {
    if (e instanceof ApiError && e.error.code === 'AgentWorking') useStudio.getState().refusedNow()
    else useStudio.getState().showToast(plainError(e, t()))
    return null
  }
}

/** The core is told of one opening at a time, so that the last one stays the last. */
let telling: Promise<unknown> = Promise.resolve()
let last = 0
/** Shown at once; the core remembers it with the project and tells the other windows. */
export function openTimeline(id: string): void {
  const st = useStudio.getState()
  if (st.currentSequence === id || !st.sequences.has(id)) return
  const mine = ++last
  // One that another followed meanwhile is not worth telling.
  telling = telling.then(() => (mine === last && useStudio.getState().dir === st.dir ? change({ do: 'open', timeline: id }) : undefined))
  st.setCurrentSequence(id, telling)
}

/** The timeline before (-1) or after (1) the open one; at the end it goes round. */
export function stepTimeline(by: 1 | -1): void {
  const s = useStudio.getState()
  const ids = s.project?.sequenceIds ?? []
  const to = ids[(ids.indexOf(s.currentSequence ?? '') + by + ids.length) % ids.length]
  if (to) openTimeline(to)
}

export async function newTimeline(): Promise<void> {
  if (useStudio.getState().refusedNow()) return
  await change({ do: 'new', name: freeName(timelinesOf(useStudio.getState())) })
}

export async function duplicateTimeline(of: Sequence): Promise<void> {
  if (useStudio.getState().refusedNow()) return
  await change({ do: 'duplicate', timeline: of.id, name: copyName(timelinesOf(useStudio.getState()), of) })
}

/** A version of it in another shape, fitted into the new frame, with its short side. */
export async function duplicateAs(of: Sequence, shape: Shape): Promise<void> {
  const s = useStudio.getState()
  if (s.refusedNow() || !s.project) return
  const all = timelinesOf(s)
  const name = freeOf(all, `${timelineName(of)} ${shape.id}`)
  const frame = inShape(shape, frameOf(s.project, of))
  const made = await change({ do: 'duplicate', timeline: of.id, name, ...frame })
  // Whoever stands at the side of a clip is outside the new frame now.
  const project = { ...s.project, ...frame }
  const cutOff = of.tracks.some((x) => x.kind === 'video' && x.items.some((item) => item.type === 'clip' && canReframe({ item, asset: s.project!.assets[item.asset], project })))
  if (made && cutOff) useStudio.getState().showToast(t().reframe.made(shape.id), { offer: { label: t().reframe.people, run: () => void findPerson(made) }, timeline: made })
}

export async function renameTimeline(of: Sequence, name: string): Promise<void> {
  const to = name.trim()
  if (!to || to === timelineName(of) || useStudio.getState().refusedNow()) return
  await change({ do: 'rename', timeline: of.id, name: to })
}

/** Undo brings it back, so it only asks when it would take clips out of other timelines, which are out of sight. */
export async function deleteTimeline(of: Sequence): Promise<void> {
  const s = useStudio.getState()
  if (s.refusedNow()) return
  const m = t()
  const where = heldBy(s, of.id)
  const called = (q: Sequence) => timelineName(q, m)
  if (where.length && !(await askConfirm(m.timelines.deleteUsed(called(of), where.map(called)), m.commands.delete, undefined, true))) return
  await change({ do: 'delete', timeline: of.id, ...(where.length ? { evenIfUsed: true } : {}) })
}

/** Whether the list can be changed now: a project is open and no agent works. */
export const canChangeTimelines = (s: StudioState): boolean => s.project !== null && !agentBusy(s)
