// A dialog keeps the keyboard when its button switches itself off while it works (ui/dialogKeys.ts).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import type { ReactNode } from 'react'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { AgentDock } from '../src/panels/AgentDock'
import { Preview } from '../src/preview/Preview'
import { useStudio } from '../src/store'
import { useCommandKeys } from '../src/timeline/commands'
import { keepKeysInDialog } from '../src/ui/dialogKeys'
import { clean, clip, openProject, track } from './pressed'

let stop = () => {}
beforeEach(() => {
  clean()
  stop = keepKeysInDialog()
})
afterEach(() => {
  stop()
  cleanup()
})

const Box = ({ name, onEscape, focusable = true }: { name: string; onEscape: () => void; focusable?: boolean }) => (
  <div role="dialog" aria-modal="true" aria-label={name} {...(focusable ? { tabIndex: -1 } : {})} onKeyDown={(e) => e.key === 'Escape' && onEscape()}>
    <button disabled>Export</button>
    <button>Cancel {name}</button>
  </div>
)

describe('Escape on an open list', () => {
  it('closes the list, not the window around it', () => {
    const close = vi.fn()
    render(
      <div role="dialog" aria-modal="true" onKeyDown={(e) => e.key === 'Escape' && close()}>
        <select aria-label="List">
          <option>One</option>
        </select>
      </div>,
    )
    const list = screen.getByRole('combobox') as HTMLSelectElement
    // The browser says that it is open; the focus is on one of its options then.
    let open = true
    const matches = list.matches.bind(list)
    list.matches = ((q: string) => (q === ':open' ? open : matches(q))) as typeof list.matches
    // The browser closes the list itself: nothing may keep it from that.
    expect(fireEvent.keyDown(list.options[0]!, { key: 'Escape' })).toBe(true)
    expect(close).not.toHaveBeenCalled()
    open = false
    fireEvent.keyDown(list, { key: 'Escape' })
    expect(close).toHaveBeenCalledTimes(1)
  })
})

describe('keys while a dialog is open and the focus is nowhere', () => {
  it('Escape closes the dialog on top, once', () => {
    const [under, top] = [vi.fn(), vi.fn()]
    render(
      <>
        <Box name="a" onEscape={under} />
        <Box name="b" onEscape={top} />
      </>,
    )
    expect(document.activeElement).toBe(document.body)
    fireEvent.keyDown(document.body, { key: 'Escape' })
    expect(top).toHaveBeenCalledTimes(1)
    expect(under).not.toHaveBeenCalled()
  })

  it('any other key puts the focus back into it', () => {
    render(<Box name="a" onEscape={vi.fn()} focusable={false} />)
    fireEvent.keyDown(document.body, { key: 'Tab' })
    expect(document.activeElement).toBe(screen.getByText('Cancel a'))
  })

  it('a dialog that is fading away, or a focus that is somewhere, is left alone', () => {
    const esc = vi.fn()
    render(
      <>
        <div data-leaving="">
          <Box name="a" onEscape={esc} />
        </div>
        <input aria-label="other" />
      </>,
    )
    fireEvent.keyDown(document.body, { key: 'Escape' })
    screen.getByLabelText('other').focus()
    fireEvent.keyDown(screen.getByLabelText('other'), { key: 'Escape' })
    expect(esc).not.toHaveBeenCalled()
  })

  it('Tab goes round in it, both ways, and a focus left behind it comes back', () => {
    const [esc, pressed] = [vi.fn(), vi.fn()]
    render(
      <>
        <button onClick={pressed} onKeyDown={pressed}>
          Behind
        </button>
        <div role="dialog" aria-modal="true" aria-label="a" tabIndex={-1} onKeyDown={(e) => e.key === 'Escape' && esc()}>
          <button>First</button>
          <button disabled>Off</button>
          <button>Last</button>
        </div>
      </>,
    )
    const [first, last, back] = ['First', 'Last', 'Behind'].map((t) => screen.getByText(t))
    last!.focus()
    fireEvent.keyDown(last!, { key: 'Tab' })
    // Where the browser goes from the last button of the page.
    back!.focus()
    expect(document.activeElement).toBe(first)
    fireEvent.keyDown(first!, { key: 'Tab', shiftKey: true })
    back!.focus()
    expect(document.activeElement).toBe(last)
    // A click behind it, then a key: the dialog's, not the button's.
    back!.focus()
    fireEvent.keyDown(back!, { key: 'Enter' })
    expect([document.activeElement?.getAttribute('aria-label'), pressed.mock.calls.length]).toEqual(['a', 0])
    back!.focus()
    fireEvent.keyDown(back!, { key: 'Escape' })
    expect(esc).toHaveBeenCalledTimes(1)
  })

  it('a menu over a dialog keeps the focus', () => {
    render(
      <>
        <Box name="a" onEscape={vi.fn()} />
        <div role="menu">
          <button role="menuitem">Rename</button>
        </div>
      </>,
    )
    screen.getByRole('menuitem').focus()
    fireEvent.keyDown(screen.getByRole('menuitem'), { key: 'ArrowDown' })
    expect(document.activeElement).toBe(screen.getByRole('menuitem'))
  })

  it('nothing behind it answers: no undo, no new project, no play, no agent window', async () => {
    await openProject([track('V1', 'video', [clip('p', 0)])])
    const step = { id: 'h', actor: { kind: 'human', name: 'user' }, runId: null, description: '', at: '', undone: false }
    useStudio.setState({ history: { entries: [step], runs: [] }, agentOpen: false, newProjectOpen: false } as never)
    const undone = vi.spyOn(useStudio.getState(), 'sendHeld')
    const Studio = ({ children }: { children?: ReactNode }) => {
      useCommandKeys()
      return (
        <>
          <Preview />
          <AgentDock />
          {children}
        </>
      )
    }
    const { rerender } = render(
      <Studio>
        <Box name="a" onEscape={vi.fn()} />
      </Studio>,
    )
    const all = async (on: Element) => {
      const taken = [{ key: 'z', ctrlKey: true }, { key: 'n', ctrlKey: true }, { key: 'j', ctrlKey: true }, { key: ' ' }].map((k) => {
        const e = new KeyboardEvent('keydown', { ...k, bubbles: true, cancelable: true })
        act(() => void on.dispatchEvent(e))
        return e.defaultPrevented
      })
      await act(() => new Promise((r) => setTimeout(r, 10)))
      const s = useStudio.getState()
      return { taken, did: [undone.mock.calls.length, s.newProjectOpen, s.agentOpen, screen.getByTestId('btn-play').getAttribute('aria-label')] }
    }
    // Space is the dialog's own button's press.
    expect(await all(screen.getByText('Cancel a'))).toEqual({ taken: [true, true, true, false], did: [0, false, false, 'Play'] })
    rerender(<Studio />)
    expect((await all(document.body)).did).toEqual([1, true, true, 'Pause'])
    useStudio.setState({ project: null, agentOpen: false, newProjectOpen: false })
    vi.unstubAllGlobals()
  })

  it('is on in the studio', () => {
    expect(readFileSync(join(import.meta.dirname, '../src/main.tsx'), 'utf8')).toContain('keepKeysInDialog()')
  })
})
