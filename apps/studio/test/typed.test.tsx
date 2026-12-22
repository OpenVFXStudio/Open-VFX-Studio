// What is typed in a field is kept for the item it was typed for, whatever is pressed next (ui/typed.ts). A press here is
// one as the browser makes it: pointerdown, mousedown, then the focus moves; nothing blurs a field by hand.
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { createProject, type CaptionItem, type ClipItem, type Item, type Op, type Track } from '@ovs/project'
import { Toast } from '../src/panels/Layout'
import { CutInspector, FadeRows } from '../src/panels/CutInspector'
import { PropertiesPanel } from '../src/panels/PropertiesPanel'
import { KeySection } from '../src/cut/KeySection'
import { cutItem, setChroma } from '../src/cut/state'
import { ColourWheels } from '../src/colour/Wheels'
import { undoLast } from '../src/timeline/interactions'
import { Timeline } from '../src/timeline/Timeline'
import { useStudio } from '../src/store'
import { keepTyped } from '../src/ui/typed'
import { CaptionInspector } from '../src/words/CaptionInspector'
import { CaptionsPanel } from '../src/words/CaptionsPanel'
import { api } from '../src/api'
import { refused } from './publicOps'

const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
const clip = (id: string, start: number, o: Partial<ClipItem> = {}): ClipItem => ({ id, type: 'clip', start, version: 1, asset: 'a', in: 100, out: 200, volumeDb: 0, transform: T, ...o })
const line = (id: string, start: number): CaptionItem => ({ id, type: 'caption', start, version: 1, duration: 100, text: `words ${id}`, style: 'default' })
const track = (id: string, kind: Track['kind'], items: Item[]): Track => ({ id, kind, name: id, muted: false, items })
const chroma = { color: '#00ff00', range: 0.3, edge: 0.1, spill: 0.5 }
const base = () => [
  track('V1', 'video', [clip('p', 0, { chroma, transition: { to: 'q', kind: 'dissolve', length: 10 } }), clip('q', 100, { chroma, transition: { to: 'r', kind: 'dissolve', length: 10 } }), clip('r', 200)]),
  track('K', 'caption', [line('c', 0), line('d', 100)]),
]
// Rows from the top at the small size: captions, then V1.
const Y = { k: 26 + 14, v1: 26 + 28 + 14, none: 26 + 56 + 60 }

const posts: { url: string; body: { ops: Op[]; description?: string } }[] = []
const edits = () => posts.filter((p) => p.url === '/api/ops')
let answer: ((u: string) => Promise<void>) | null = null
let kept = false
let stop = () => {}
let rev = 0

async function open(...chosen: string[]) {
  rev = 0
  const p = createProject('T')
  const seq = { ...p.sequence, id: 's', tracks: base() }
  const a = { id: 'a', path: 'a.mp4', kind: 'video' as const, durationFrames: 900, srcFps: 30, width: 16, height: 9, hasAudio: true, vfr: false, proxy: null, meta: {} }
  const project = { ...p.project, assets: { a }, sequenceIds: ['s'], mainSequence: 's' }
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string; keepalive?: boolean }) => {
    const u = String(url)
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (init?.method === 'POST') {
      const body = JSON.parse(init.body ?? '{}')
      kept = init.keepalive === true
      await answer?.(u)
      posts.push({ url: u, body })
      if (u === '/api/ops') {
        const why = refused(body.ops)
        if (why) return new Response(JSON.stringify({ error: { code: 'Invalid', message: why } }), { status: 400 })
        useStudio.getState().handleEvent({ type: 'ops', actor: body.actor, ops: body.ops, touched: {}, clientBatchId: body.clientBatchId, rev: ++rev } as never)
      }
      return ok({ rev, touched: {}, undone: 1, conflicts: [] })
    }
    if (u === '/api/project') return ok({ dir: '/p', project, rev: 0 })
    if (u.startsWith('/api/sequence/')) return ok({ ...seq, rev: 0 })
    if (u.startsWith('/api/history')) return ok({ entries: edits().map((e, i) => ({ id: `h${i}`, actor: { kind: 'human', name: 'user' }, runId: null, description: '', at: '', undone: false })), runs: [] })
    return ok({ jobs: [], comments: [], agents: [], entries: [], runs: [] })
  })
  await useStudio.getState().load()
  useStudio.setState({ lang: 'en', selection: chosen, cuts: [], playhead: 0, tool: 'select', snapping: false, linking: true, closeGaps: false, toast: null, range: null })
}
const item = (id: string) => useStudio.getState().sequences.get('s')!.tracks.flatMap((t) => t.items).find((i) => i.id === id) as ClipItem & CaptionItem

/** A press as the browser makes it: the focus moves to what takes it, after pointerdown and mousedown, else to nothing. */
function press(el: Element, x = 0, y = 0, o: object = {}) {
  const at = { clientX: x, clientY: y, pointerId: 1, button: 0, ...o }
  fireEvent.pointerDown(el, at)
  if (!fireEvent.mouseDown(el, at)) return
  const takes = el.closest<HTMLElement>('button, input, textarea, select, [tabindex]')
  if (takes) takes.focus()
  else (document.activeElement as HTMLElement | null)?.blur()
}
const release = (el: Element, x = 0, y = 0) => fireEvent.pointerUp(el, { clientX: x, clientY: y, pointerId: 1 })
const click = (el: Element, x = 0, y = 0) => {
  press(el, x, y)
  release(el, x, y)
  fireEvent.click(el)
}
const canvas = () => screen.getByTestId('timeline-canvas')
/** The focus goes into the field and `text` is typed over what is there. */
function type(field: HTMLElement, text: string) {
  field.focus()
  fireEvent.change(field, { target: { value: text } })
}

beforeEach(() => {
  posts.length = 0
  answer = null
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
  stop = keepTyped()
})
afterEach(() => {
  stop()
  cleanup()
  vi.unstubAllGlobals()
})

const show = async (part: JSX.Element, ...chosen: string[]) => {
  await open(...chosen)
  render(
    <>
      <Timeline />
      {part}
      <button>Elsewhere</button>
      <Toast />
    </>,
  )
}
const words = () => screen.getByRole('textbox', { name: 'Caption text' })

describe('what is typed is kept for its own item', () => {
  it('caption words, when another line is pressed', async () => {
    await show(<CaptionInspector />, 'c')
    type(words(), 'new words')
    press(canvas(), 150, Y.k)
    expect(useStudio.getState().selection).toEqual(['d'])
    expect(item('c').text).toBe('new words')
    expect(item('d').text).toBe('words d')
    await vi.waitFor(() => expect(edits()).toHaveLength(1))
  })

  it('and when an empty place is pressed', async () => {
    await show(<CaptionInspector />, 'c')
    type(words(), 'new words')
    press(canvas(), 700, Y.none)
    expect(useStudio.getState().selection).toEqual([])
    expect(item('c').text).toBe('new words')
  })

  it('a number row of the clip', async () => {
    await show(<PropertiesPanel tab="video" />, 'p')
    type(screen.getByTestId('prop-x-field'), '40')
    press(canvas(), 150, Y.v1)
    expect([item('p').transform.x, item('q').transform.x]).toEqual([40, 0])
  })

  it('a wheel number', async () => {
    await show(<ColourWheels />, 'p')
    type(screen.getByTestId('wheel-lift-R'), '0.2')
    press(canvas(), 150, Y.v1)
    expect(JSON.stringify(item('p').color)).toContain('0.2')
    expect(item('q').color).toBeUndefined()
  })

  it('a fade and a key number', async () => {
    await show(<><FadeRows /><KeySection /></>, 'r')
    type(screen.getByTestId('prop-fade-out-field'), '1.5')
    press(canvas(), 50, Y.v1)
    expect([item('r').fadeOut, item('p').fadeOut]).toEqual([45, undefined])
    type(screen.getByTestId('prop-chroma-range-field'), '77')
    press(canvas(), 150, Y.v1)
    expect([item('p').chroma!.range, item('q').chroma!.range]).toEqual([0.77, 0.3])
  })

  it('a caption size, set for one line', async () => {
    await show(<CaptionInspector />, 'c')
    fireEvent.click(screen.getByRole('radio', { name: 'This line' }))
    type(screen.getByRole('spinbutton', { name: 'Size' }), '80')
    press(canvas(), 150, Y.k)
    expect([item('c').look, item('d').look]).toEqual([{ size: 80 }, undefined])
    fireEvent.click(screen.getByRole('radio', { name: 'Whole track' }))
  })

  it('a transition length goes to the transition it was typed for', async () => {
    // The mark of a transition in the timeline: chosen by the press.
    await show(<><CutInspector /><button onPointerDown={() => useStudio.getState().setCuts(['q'])}>The next one</button></>)
    act(() => useStudio.getState().setCuts(['p']))
    type(screen.getByTestId('prop-cut-length-field'), '0.6')
    press(screen.getByText('The next one'))
    expect([item('p').transition!.length, item('q').transition!.length]).toEqual([18, 10])
  })

  it('a drag that starts by the same press moves the clip with the new words: one edit each', async () => {
    await show(<CaptionInspector />, 'd')
    type(words(), 'new words')
    press(canvas(), 150, Y.k)
    fireEvent.pointerMove(canvas(), { clientX: 160, clientY: Y.k, pointerId: 1 })
    fireEvent.pointerMove(canvas(), { clientX: 190, clientY: Y.k, pointerId: 1 })
    release(canvas(), 190, Y.k)
    await vi.waitFor(() => expect(edits()).toHaveLength(2))
    expect([item('d').text, item('d').start]).toEqual(['new words', 140])
    expect(edits().map((e) => e.body.ops.map((o) => o.op))).toEqual([['setItem'], ['moveItem']])
    expect(useStudio.getState().toast).toBeNull()
  })

  it('Escape throws it away, whatever is pressed next', async () => {
    await show(<CaptionInspector />, 'c')
    type(words(), 'new words')
    fireEvent.keyDown(words(), { key: 'Escape' })
    press(canvas(), 150, Y.k)
    expect(item('c').text).toBe('words c')
    expect(edits()).toHaveLength(0)
  })

  it('a syllable still being composed is kept whole', async () => {
    await show(<CaptionInspector />, 'c')
    words().focus()
    fireEvent.compositionStart(words())
    fireEvent.change(words(), { target: { value: '안녀' } })
    fireEvent.change(words(), { target: { value: '안녕' } })
    press(canvas(), 150, Y.k)
    expect(item('c').text).toBe('안녕')
    await vi.waitFor(() => expect(edits()).toHaveLength(1))
  })

  it('Undo pressed with words in the field takes back those words, not the edit before them', async () => {
    await show(<CaptionInspector />, 'c')
    // The core is slow to take the words.
    let go = () => {}
    answer = (u) => (u === '/api/ops' ? new Promise((r) => (go = r)) : Promise.resolve())
    type(words(), 'new words')
    click(screen.getByText('Elsewhere'))
    const undone = undoLast(api, () => {})
    await new Promise((r) => setTimeout(r, 20))
    expect(posts.map((p) => p.url)).not.toContain('/api/undo')
    go()
    await undone
    expect(posts.map((p) => p.url).filter((u) => u === '/api/ops' || u === '/api/undo')).toEqual(['/api/ops', '/api/undo'])
  })

  it('Alt+F4 keeps them', async () => {
    await show(<CaptionInspector />, 'c')
    type(words(), 'new words')
    fireEvent.keyDown(words(), { key: 'F4', altKey: true })
    expect(item('c').text).toBe('new words')
  })

  it('closing the window keeps them', async () => {
    await show(<CaptionInspector />, 'c')
    type(words(), 'new words')
    fireEvent(window, new Event('beforeunload'))
    expect(item('c').text).toBe('new words')
    await vi.waitFor(() => expect(edits()).toHaveLength(1))
    // The request goes on after the page is gone.
    expect(kept).toBe(true)
  })
})

describe('an agent that begins while something is typed', () => {
  const works = (editing: unknown[] = [{ actor: 'claude', runId: 'r', description: 'Trim', sinceSec: 0, side: 'inApp' }]) => act(() => useStudio.setState({ agentWork: { editing, stopped: null } as never }))
  const told = () => screen.queryAllByText(/^Your edit was not applied\./).length
  afterEach(() => void useStudio.setState({ agentWork: { editing: [], stopped: null }, toast: null }))

  it('a caption line keeps the words until they can be saved, and says so', async () => {
    await show(<CaptionsPanel />)
    fireEvent.doubleClick(screen.getAllByRole('option')[0]!)
    const field = () => screen.getByRole('textbox', { name: 'Caption text' }) as HTMLTextAreaElement
    type(field(), 'new words')
    works()
    fireEvent.keyDown(field(), { key: 'Enter' })
    expect([field().value, field().disabled, told(), item('c').text]).toEqual(['new words', false, 1, 'words c'])
    works([])
    fireEvent.keyDown(field(), { key: 'Enter' })
    expect(item('c').text).toBe('new words')
  })

  it('the words in the inspector stay in the field too', async () => {
    await show(<CaptionInspector />, 'c')
    type(words(), 'new words')
    works()
    press(screen.getByText('Elsewhere'))
    expect([(words() as HTMLTextAreaElement).value, told()]).toEqual(['new words', 1])
    works([])
    words().focus()
    press(screen.getByText('Elsewhere'))
    expect(item('c').text).toBe('new words')
  })

  it('a number goes back, and says so', async () => {
    await show(<PropertiesPanel tab="video" />, 'p')
    const field = screen.getByTestId('prop-x-field') as HTMLInputElement
    type(field, '40')
    works()
    expect([field.value, told()]).toEqual(['0', 1])
  })

  it('with nothing half made it says nothing', async () => {
    await show(<><PropertiesPanel tab="video" /><ColourWheels /></>, 'p')
    screen.getByTestId('prop-x-field').focus()
    works()
    expect(told()).toBe(0)
  })

  it('a key drag or a mask drag let go after it began says so', async () => {
    await show(<KeySection />, 'p')
    works()
    act(() => setChroma(cutItem(useStudio.getState())!, { range: 0.5 }))
    expect(told()).toBe(1)
  })
})

describe('the focus', () => {
  it('stays in the field for a press in it, on a scroll bar, or on a button that works at the text cursor', async () => {
    render(
      <>
        <textarea aria-label="f" />
        <button data-keeps-cursor="" onMouseDown={(e) => e.preventDefault()}>
          Mine
        </button>
      </>,
    )
    const f = screen.getByLabelText('f')
    f.focus()
    press(f)
    expect(document.activeElement).toBe(f)
    press(screen.getByText('Mine'))
    expect(document.activeElement).toBe(f)
    const list = document.createElement('div')
    list.style.overflow = 'auto'
    document.body.append(list)
    Object.defineProperties(list, { clientWidth: { value: 90 }, clientHeight: { value: 50 } })
    const e = new MouseEvent('pointerdown', { bubbles: true })
    Object.defineProperties(e, { offsetX: { value: 95 }, offsetY: { value: 10 } })
    list.dispatchEvent(e)
    expect(document.activeElement).toBe(f)
    list.remove()
  })

  it('the studio watches from its start', () => {
    expect(readFileSync(join(__dirname, '../src/main.tsx'), 'utf8')).toMatch(/^ {2}keepTyped\(\)$/m)
  })
})
