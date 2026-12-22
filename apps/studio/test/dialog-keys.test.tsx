// A dialog keeps the keyboard when its button switches itself off while it works (ui/dialogKeys.ts).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { keepKeysInDialog } from '../src/ui/dialogKeys'

let stop = () => {}
beforeEach(() => {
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

  it('is on in the studio', () => {
    expect(readFileSync(join(import.meta.dirname, '../src/main.tsx'), 'utf8')).toContain('keepKeysInDialog()')
  })
})
