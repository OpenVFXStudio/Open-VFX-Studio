// A small project behind the real store and a core that answers, and a pointer that presses as the browser does.
import { fireEvent } from '@testing-library/react'
import { vi } from 'vitest'
import { createProject, type CaptionItem, type ClipItem, type Item, type Op, type Track } from '@ovs/project'
import { useStudio } from '../src/store'
import { refused } from './publicOps'

const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
export const clip = (id: string, start: number, o: Partial<ClipItem> = {}): ClipItem => ({ id, type: 'clip', start, version: 1, asset: 'a', in: 100, out: 200, volumeDb: 0, transform: T, ...o })
export const line = (id: string, start: number): CaptionItem => ({ id, type: 'caption', start, version: 1, duration: 100, text: `words ${id}`, style: 'default' })
export const track = (id: string, kind: Track['kind'], items: Item[]): Track => ({ id, kind, name: id, muted: false, items })

/** What the studio asked the core to do. `kept`: the request outlives its page. */
export const posts: { url: string; body: { ops: Op[]; description?: string }; kept: boolean }[] = []
export const edits = () => posts.filter((p) => p.url === '/api/ops')
/** `wait`: what an answer waits for. */
export const core: { wait: ((url: string) => Promise<void>) | null } = { wait: null }

export async function openProject(tracks: Track[], chosen: string[] = []) {
  let rev = 0
  const p = createProject('T')
  const seq = { ...p.sequence, id: 's', tracks }
  const a = { id: 'a', path: 'a.mp4', kind: 'video' as const, durationFrames: 900, srcFps: 30, width: 16, height: 9, hasAudio: true, vfr: false, proxy: null, meta: {} }
  const project = { ...p.project, assets: { a }, sequenceIds: ['s'], mainSequence: 's' }
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string; keepalive?: boolean }) => {
    const u = String(url)
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (init?.method === 'POST') {
      const body = JSON.parse(init.body ?? '{}')
      await core.wait?.(u)
      posts.push({ url: u, body, kept: init.keepalive === true })
      if (u === '/api/ops') {
        const why = refused(body.ops)
        if (why) return new Response(JSON.stringify({ error: { code: 'Invalid', message: why } }), { status: 400 })
        useStudio.getState().handleEvent({ type: 'ops', actor: body.actor, ops: body.ops, touched: {}, clientBatchId: body.clientBatchId, rev: ++rev } as never)
      }
      return ok({ rev, touched: {}, undone: 1, conflicts: [] })
    }
    if (u === '/api/project') return ok({ dir: '/p', project, rev: 0 })
    if (u.startsWith('/api/sequence/')) return ok({ ...seq, rev: 0 })
    if (u.startsWith('/api/history')) return ok({ entries: edits().map((_, i) => ({ id: `h${i}`, actor: { kind: 'human', name: 'user' }, runId: null, description: '', at: '', undone: false })), runs: [] })
    if (u.startsWith('/api/noise')) return ok({ unsteady: null, model: null, cleaned: { everyone: false, oneVoice: false }, older: false, seconds: { everyone: null, oneVoice: null } })
    return ok({ jobs: [], comments: [], agents: [], entries: [], runs: [] })
  })
  await useStudio.getState().load()
  useStudio.setState({ lang: 'en', selection: chosen, cuts: [], playhead: 0, tool: 'select', snapping: false, linking: true, closeGaps: false, toast: null, range: null, agentWork: { editing: [], stopped: null } })
}
/** An item by its id, with what a clip and a caption have (the test knows which one it asked for). */
type Any = Omit<ClipItem, 'type'> & Omit<CaptionItem, 'type'>
export const item = (id: string) => useStudio.getState().sequences.get('s')!.tracks.flatMap((t) => t.items).find((i) => i.id === id) as unknown as Any

/** Before each test: nothing asked yet, and what jsdom has not. */
export function clean(): void {
  posts.length = 0
  core.wait = null
  localStorage.clear()
  localStorage.setItem('ovs.timeline.rowSize', 's')
  if (!('PointerEvent' in globalThis))
    (globalThis as any).PointerEvent = class extends MouseEvent {
      pointerId: number
      constructor(type: string, o: any) {
        super(type, o)
        this.pointerId = o?.pointerId ?? 1
      }
    }
  HTMLCanvasElement.prototype.getContext = (() => null) as never
}

/** A press as the browser makes it: the focus moves to what takes it, after pointerdown and mousedown, else to nothing. */
export function press(el: Element, x = 0, y = 0, o: object = {}) {
  const at = { clientX: x, clientY: y, pointerId: 1, button: 0, ...o }
  fireEvent.pointerDown(el, at)
  if (!fireEvent.mouseDown(el, at)) return
  const takes = el.closest<HTMLElement>('button, input, textarea, select, [tabindex]')
  if (takes) takes.focus()
  else (document.activeElement as HTMLElement | null)?.blur()
}
export const release = (el: Element, x = 0, y = 0) => {
  fireEvent.pointerUp(el, { clientX: x, clientY: y, pointerId: 1 })
  fireEvent.mouseUp(el, { clientX: x, clientY: y })
}
export const click = (el: Element, x = 0, y = 0) => {
  press(el, x, y)
  release(el, x, y)
  fireEvent.click(el, { clientX: x, clientY: y })
}
/** The focus goes into the field and `text` is typed over what is there. */
export function type(field: HTMLElement, text: string) {
  field.focus()
  fireEvent.change(field, { target: { value: text } })
}
