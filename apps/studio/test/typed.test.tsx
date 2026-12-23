// What is typed in a field is kept for the item it was typed for, whatever is pressed next (ui/typed.ts). A press here is
// one as the browser makes it: pointerdown, mousedown, then the focus moves; nothing blurs a field by hand.
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { Toast } from '../src/panels/Layout'
import { CutInspector, FadeRows } from '../src/panels/CutInspector'
import { PropertiesPanel } from '../src/panels/PropertiesPanel'
import { KeySection } from '../src/cut/KeySection'
import { cutItem, setChroma } from '../src/cut/state'
import { OneColour } from '../src/colour/OneColour'
import { ColourWheels } from '../src/colour/Wheels'
import { undoLast } from '../src/timeline/interactions'
import { Timeline } from '../src/timeline/Timeline'
import { useStudio } from '../src/store'
import { keepTyped } from '../src/ui/typed'
import { CaptionInspector } from '../src/words/CaptionInspector'
import { CaptionsPanel } from '../src/words/CaptionsPanel'
import { api } from '../src/api'
import { clean, click, clip, core, edits, item, line, openProject, posts, press, release, track, type } from './pressed'

const chroma = { color: '#00ff00', range: 0.3, edge: 0.1, spill: 0.5 }
const base = () => [
  track('V1', 'video', [clip('p', 0, { chroma, transition: { to: 'q', kind: 'dissolve', length: 10 } }), clip('q', 100, { chroma, transition: { to: 'r', kind: 'dissolve', length: 10 } }), clip('r', 200)]),
  track('K', 'caption', [line('c', 0), line('d', 100)]),
]
// Rows from the top at the small size: captions, then V1.
const Y = { k: 26 + 14, v1: 26 + 28 + 14, none: 26 + 56 + 60 }

let stop = () => {}
const open = (...chosen: string[]) => openProject(base(), chosen)
const canvas = () => screen.getByTestId('timeline-canvas')
beforeEach(() => {
  clean()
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

  it('how far the one colour of a grade reaches, as one edit', async () => {
    await show(<OneColour />, 'p')
    act(() => void useStudio.getState().applyLocal(['p', 'q'].map((id) => ({ op: 'setItem', sequence: 's', item: id, patch: { color: { pick: '#c81e1e', pickRange: 0.2 } }, expect: 1 }) as never)))
    await vi.waitFor(() => expect(edits()).toHaveLength(1))
    type(screen.getByTestId('prop-pickRange-field'), '70')
    press(canvas(), 150, Y.v1)
    expect([item('p').color!.pickRange, item('q').color!.pickRange]).toEqual([0.7, 0.2])
    await vi.waitFor(() => expect(edits()).toHaveLength(2))
  })

  it('the motion blur of a transition, as one edit', async () => {
    await show(<><CutInspector /><button onPointerDown={() => useStudio.getState().setCuts(['q'])}>The next one</button></>)
    act(() => void useStudio.getState().applyLocal(['p', 'q'].map((id) => ({ op: 'setItem', sequence: 's', item: id, patch: { transition: { to: id === 'p' ? 'q' : 'r', kind: 'push', length: 10 } }, expect: 1 }) as never)))
    await vi.waitFor(() => expect(edits()).toHaveLength(1))
    act(() => useStudio.getState().setCuts(['p']))
    type(screen.getByTestId('prop-cut-motionBlur-field'), '60')
    press(screen.getByText('The next one'))
    expect([item('p').transition!.settings, item('q').transition!.settings]).toEqual([{ motionBlur: 60 }, undefined])
    await vi.waitFor(() => expect(edits()).toHaveLength(2))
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
    core.wait = (u) => (u === '/api/ops' ? new Promise((r) => (go = r)) : Promise.resolve())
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
    expect(edits()[0]!.kept).toBe(true)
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

  it('a caption size goes back too, and says so', async () => {
    await show(<CaptionInspector />, 'c')
    const field = screen.getByRole('spinbutton', { name: 'Size' }) as HTMLInputElement
    const before = field.value
    type(field, '80')
    works()
    expect([field.value, told()]).toEqual([before, 1])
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
  it('goes back to the timeline once Enter has kept a number, so the next key is the timeline\'s', async () => {
    await show(<div data-panel="inspector"><PropertiesPanel /></div>, 'p')
    const field = screen.getByTestId('prop-scale-field')
    type(field, '55')
    await act(async () => void fireEvent.keyDown(field, { key: 'Enter' }))
    await act(() => new Promise((r) => setTimeout(r)))
    expect(item('p').transform.scale).toBe(0.55)
    expect(edits()).toHaveLength(1)
    expect(document.activeElement).toBe(screen.getByTestId('timeline'))
  })

  it('stays with Enter in words, in a dialog, and while a letter is being put together', async () => {
    render(
      <>
        <div data-panel="inspector">
          <textarea aria-label="words" />
          <input aria-label="n" inputMode="decimal" />
        </div>
        <div role="dialog" data-panel="x">
          <input aria-label="in a dialog" inputMode="decimal" />
        </div>
      </>,
    )
    for (const [name, o] of [['words', {}], ['in a dialog', {}], ['n', { isComposing: true }]] as const) {
      const f = screen.getByLabelText(name)
      f.focus()
      fireEvent.keyDown(f, { key: 'Enter', ...o })
      await new Promise((r) => setTimeout(r))
      expect(document.activeElement, name).toBe(f)
    }
  })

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
