// The shared loading and opening pieces (DESIGN.md §9): skeletons instead of "Loading…", things that grow open in
// place, floating things that fade out before they go, and the shared scroll area (DESIGN.md §4).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { useState } from 'react'
import { Skeleton, Sweep } from '../src/ui/Skeleton'
import { Grow } from '../src/ui/Grow'
import { Leave, useLeaving } from '../src/ui/Leave'
import { ContextMenu } from '../src/ui/ContextMenu'

/** Pretends the window can animate (jsdom has no matchMedia, which the pieces read as "no motion"). */
function motion(reduced: boolean) {
  vi.stubGlobal(
    'matchMedia',
    vi.fn((q: string) => ({ matches: reduced && q.includes('reduce'), media: q, addEventListener() {}, removeEventListener() {} })),
  )
}

beforeEach(() => vi.useFakeTimers())
afterEach(() => {
  cleanup()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('Skeleton', () => {
  it('marks its region busy and says what it waits for at once, but draws its shapes only after 150 ms', () => {
    const { container } = render(<Skeleton kind="rows" label="Loading recent projects" />)
    const region = container.querySelector('.skeleton')!
    expect(region.getAttribute('aria-busy')).toBe('true')
    expect(screen.getByRole('status').textContent).toBe('Loading recent projects')
    // Outside the busy region: screen readers may hold back what changes under aria-busy.
    expect(region.contains(screen.getByRole('status'))).toBe(false)
    expect(region.querySelectorAll('.skel')).toHaveLength(0)
    act(() => void vi.advanceTimersByTime(149))
    expect(region.querySelectorAll('.skel')).toHaveLength(0)
    act(() => void vi.advanceTimersByTime(1))
    const shapes = region.querySelectorAll('.skel')
    // Three rows when the count is unknown; the shapes are decoration only.
    expect(shapes).toHaveLength(3)
    for (const s of shapes) expect(s.getAttribute('aria-hidden')).toBe('true')
  })

  it('draws the last known count, up to eight, in the chosen shape', () => {
    const { container, rerender } = render(<Skeleton kind="tile" count={5} label="x" />)
    act(() => void vi.advanceTimersByTime(150))
    expect(container.querySelector('.skeleton')!.className).toContain('skeleton-tile')
    expect(container.querySelectorAll('.skel')).toHaveLength(5)
    rerender(<Skeleton kind="lines" count={20} label="x" />)
    expect(container.querySelector('.skeleton')!.className).toContain('skeleton-lines')
    expect(container.querySelectorAll('.skel')).toHaveLength(8)
  })

  it('takes the class of the list it stands in for, so its shapes lay out like the real items', () => {
    const { container } = render(<Skeleton kind="tile" count={2} label="x" className="store-cards" />)
    expect(container.querySelector('.skeleton.store-cards')).toBeTruthy()
  })

  it('Sweep is a decorative light line for work in progress', () => {
    const { container } = render(<Sweep />)
    const s = container.querySelector('.sweep-line')!
    expect(s.getAttribute('aria-hidden')).toBe('true')
  })
})

describe('Grow', () => {
  function Toggle({ start = false }: { start?: boolean }) {
    const [open, setOpen] = useState(start)
    return (
      <>
        <button type="button" onClick={() => setOpen((o) => !o)}>
          toggle
        </button>
        <Grow open={open}>
          <p>inside</p>
        </Grow>
      </>
    )
  }
  const click = () => act(() => screen.getByRole('button', { name: 'toggle' }).click())
  const grow = (c: HTMLElement) => c.querySelector<HTMLElement>('.grow')

  it('is not there while closed, and open at once (no animation) when it starts open', () => {
    motion(false)
    const closed = render(<Toggle />)
    expect(grow(closed.container)).toBeNull()
    closed.unmount()
    const { container } = render(<Toggle start />)
    expect(grow(container)!.dataset.state).toBe('open')
  })

  it('grows open over 180 ms and shrinks closed over 120 ms, then leaves the page', () => {
    motion(false)
    const { container } = render(<Toggle />)
    click()
    expect(screen.getByText('inside')).toBeTruthy()
    expect(grow(container)!.dataset.state).toBe('opening')
    act(() => void vi.advanceTimersByTime(180))
    expect(grow(container)!.dataset.state).toBe('open')
    click()
    expect(grow(container)!.dataset.state).toBe('closing')
    // While it closes it is out of the way of the keyboard and screen readers.
    expect(grow(container)!.getAttribute('aria-hidden')).toBe('true')
    act(() => void vi.advanceTimersByTime(119))
    expect(grow(container)).toBeTruthy()
    act(() => void vi.advanceTimersByTime(1))
    expect(grow(container)).toBeNull()
  })

  it('opened again while closing, it grows back instead of leaving', () => {
    motion(false)
    const { container } = render(<Toggle start />)
    click()
    act(() => void vi.advanceTimersByTime(60))
    click()
    expect(grow(container)!.dataset.state).toBe('opening')
    act(() => void vi.advanceTimersByTime(500))
    expect(grow(container)!.dataset.state).toBe('open')
  })

  it('with reduced motion it simply appears and goes', () => {
    motion(true)
    const { container } = render(<Toggle />)
    click()
    expect(grow(container)!.dataset.state).toBe('open')
    click()
    expect(grow(container)).toBeNull()
  })
})

describe('Leave', () => {
  function Holder({ show }: { show: boolean }) {
    return <Leave>{show && <div className="dialog">hello</div>}</Leave>
  }
  function Portal() {
    return <span data-testid="portal">{useLeaving() ? 'leaving' : 'here'}</span>
  }

  it('keeps a closed floating thing for 120 ms, faded and out of reach, then drops it', () => {
    motion(false)
    const { container, rerender } = render(<Holder show />)
    expect(container.querySelector('.leave')!.hasAttribute('data-leaving')).toBe(false)
    rerender(<Holder show={false} />)
    const box = container.querySelector('.leave')!
    expect(box.hasAttribute('data-leaving')).toBe(true)
    expect(box.getAttribute('aria-hidden')).toBe('true')
    expect(screen.getByText('hello')).toBeTruthy()
    act(() => void vi.advanceTimersByTime(120))
    expect(screen.queryByText('hello')).toBeNull()
  })

  it('tells what it holds that it is leaving (for menus drawn in a portal)', () => {
    motion(false)
    const { rerender } = render(<Leave>{<Portal />}</Leave>)
    expect(screen.getByTestId('portal').textContent).toBe('here')
    rerender(<Leave>{false}</Leave>)
    expect(screen.getByTestId('portal').textContent).toBe('leaving')
  })

  it('shown again while leaving, it stays, as a new one (fresh state, its opening effects run again)', () => {
    motion(false)
    let mounts = 0
    function Counted() {
      useState(() => ++mounts)
      return <div className="dialog">hello</div>
    }
    const Show = ({ show }: { show: boolean }) => <Leave>{show && <Counted />}</Leave>
    const { container, rerender } = render(<Show show />)
    rerender(<Show show={false} />)
    rerender(<Show show />)
    act(() => void vi.advanceTimersByTime(500))
    expect(container.querySelector('.leave')!.hasAttribute('data-leaving')).toBe(false)
    expect(screen.getAllByText('hello')).toHaveLength(1)
    expect(mounts).toBe(2)
  })

  it('with reduced motion (or none to read) it goes at once', () => {
    motion(true)
    const { rerender } = render(<Holder show />)
    rerender(<Holder show={false} />)
    expect(screen.queryByText('hello')).toBeNull()
  })
})

describe('a context menu leaving (drawn in a portal, outside the Leave wrapper)', () => {
  it('is out of reach and hidden from screen readers while it fades, and stops listening to the window', () => {
    motion(false)
    const onClose = vi.fn()
    const Show = ({ show }: { show: boolean }) => (
      <Leave>{show && <ContextMenu at={{ x: 10, y: 10, back: null }} label="Clip" items={[{ id: 'a', label: 'Split', run: () => undefined }]} onClose={onClose} />}</Leave>
    )
    const { rerender } = render(<Show show />)
    const menu = screen.getByRole('menu', { name: 'Clip' })
    expect(menu.getAttribute('aria-hidden')).toBeNull()
    rerender(<Show show={false} />)
    expect(menu.getAttribute('aria-hidden')).toBe('true')
    expect((menu as HTMLElement & { inert?: boolean }).inert).toBe(true)
    fireEvent.mouseDown(document.body)
    expect(onClose).not.toHaveBeenCalled()
  })
})
