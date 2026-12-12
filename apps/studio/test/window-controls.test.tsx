// The studio's own window buttons (Windows, Linux): the system's vanish over Acrylic, so the title bar draws
// minimize, maximize / restore and close in the glass style. macOS (traffic lights) and a browser get none.
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { WindowControls } from '../src/panels/WindowControls'

type Listener = (maximized: boolean) => void

function fakeShell(maximized = false) {
  let listener: Listener | null = null
  const buttons = {
    minimize: vi.fn(),
    toggleMaximize: vi.fn(),
    close: vi.fn(),
    isMaximized: () => maximized,
    onMaximized: (cb: Listener) => {
      listener = cb
      return () => (listener = null)
    },
  }
  ;(globalThis as { ovsDesktop?: unknown }).ovsDesktop = { shell: 'electron', windowButtons: buttons }
  return { buttons, emit: (m: boolean) => listener?.(m), listening: () => listener !== null }
}

afterEach(() => {
  cleanup()
  delete (globalThis as { ovsDesktop?: unknown }).ovsDesktop
})

describe('window buttons', () => {
  it('minimize, maximize and close the window', () => {
    const { buttons } = fakeShell()
    render(<WindowControls />)
    fireEvent.click(screen.getByRole('button', { name: 'Minimize' }))
    fireEvent.click(screen.getByRole('button', { name: 'Maximize' }))
    fireEvent.click(screen.getByRole('button', { name: 'Close' }))
    expect(buttons.minimize).toHaveBeenCalledOnce()
    expect(buttons.toggleMaximize).toHaveBeenCalledOnce()
    expect(buttons.close).toHaveBeenCalledOnce()
  })

  it('the middle one says Restore while the window is maximized, and follows the window', () => {
    const shell = fakeShell(true)
    const { unmount } = render(<WindowControls />)
    expect(screen.getByRole('button', { name: 'Restore' })).toBeTruthy()
    act(() => shell.emit(false))
    expect(screen.getByRole('button', { name: 'Maximize' })).toBeTruthy()
    unmount()
    expect(shell.listening()).toBe(false)
  })

  it('draws nothing where the system has its own (macOS) or there is no window (a browser)', () => {
    ;(globalThis as { ovsDesktop?: unknown }).ovsDesktop = { shell: 'electron', windowButtons: null }
    const { container } = render(<WindowControls />)
    expect(container.innerHTML).toBe('')
    cleanup()
    delete (globalThis as { ovsDesktop?: unknown }).ovsDesktop
    expect(render(<WindowControls />).container.innerHTML).toBe('')
  })
})
