// An open list (a <select>, drawn by the page since appearance: base-select) has the focus on its option: its keys are
// the list's, not the timeline's nor the viewer's (ui/field.ts).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, createEvent, fireEvent, render, screen, within } from '@testing-library/react'
import { Preview } from '../src/preview/Preview'
import { useStudio } from '../src/store'
import { useCommandKeys } from '../src/timeline/commands'
import { voiceKey } from '../src/voice/useVoiceTake'
import { buildFixture } from './fixtures'

beforeEach(() => {
  localStorage.clear()
  HTMLMediaElement.prototype.pause = () => undefined
  HTMLMediaElement.prototype.play = async () => undefined
  vi.stubGlobal('ResizeObserver', class { observe() {} unobserve() {} disconnect() {} })
  vi.stubGlobal('requestAnimationFrame', () => 1)
  vi.stubGlobal('cancelAnimationFrame', () => undefined)
  vi.stubGlobal('fetch', vi.fn(async (u: string) => new Response(JSON.stringify(String(u) === '/api/session' ? { mediaToken: 'tok' } : {}), { status: 200 })))
  const fx = buildFixture()
  useStudio.setState({ project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId, selection: [], playhead: 150, lang: 'en' })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ project: null, sequences: new Map(), currentSequence: null })
})

function Keys() {
  useCommandKeys()
  return null
}
/** The key is pressed on `on`; whether somebody took it. */
const taken = (on: Element, key: string): boolean => {
  const e = createEvent.keyDown(on, { key })
  fireEvent(on, e)
  return e.defaultPrevented
}

describe('the keys of an open list', () => {
  it('move through the list, not the playhead, in the viewer and out of it', () => {
    render(
      <>
        <Keys />
        <Preview />
        <select aria-label="elsewhere">
          <option>one</option>
        </select>
      </>,
    )
    for (const name of ['Playback speed', 'elsewhere']) {
      const list = screen.getByLabelText(name)
      for (const on of [list, within(list).getAllByRole('option')[0]!]) {
        for (const key of ['ArrowDown', 'ArrowUp', 'ArrowLeft', 'ArrowRight', 'Home', 'End', 'l', 's', ' ']) expect(taken(on, key), `${name}, ${on.tagName}: ${key}`).toBe(false)
      }
    }
    expect(useStudio.getState().playhead).toBe(150)
    expect(screen.getByTestId('btn-play').getAttribute('aria-label')).toBe('Play')
    // Outside a list they are the timeline's as ever.
    expect(taken(document.body, 'ArrowRight')).toBe(true)
  })

  it('stay the list’s while a voice is recorded', () => {
    render(
      <select aria-label="mic">
        <option>one</option>
      </select>,
    )
    const e = createEvent.keyDown(screen.getByRole('option'), { key: ' ' }) as KeyboardEvent
    Object.defineProperty(e, 'target', { value: screen.getByRole('option') })
    expect(voiceKey(e)).toBeNull()
  })
})
