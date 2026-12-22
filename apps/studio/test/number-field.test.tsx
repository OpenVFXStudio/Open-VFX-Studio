// The plain number field (ui/NumberField.tsx): a comma or a point, the arrow keys, and when it tells its value.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { useState } from 'react'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { NumberField } from '../src/ui/NumberField'

afterEach(cleanup)
const field = () => screen.getByRole('spinbutton', { name: 'Strength' }) as HTMLInputElement
const type = (value: string) => fireEvent.change(field(), { target: { value } })

function Live({ told, start = null }: { told(v: number | null): void; start?: number | null }) {
  const [v, set] = useState<number | null>(start)
  return <NumberField label="Strength" value={v} min={0} max={2} step={0.05} onChange={(x) => (told(x), set(x))} />
}

describe('a number field', () => {
  it('takes a comma or a point, and shows the point once it is left', () => {
    const told = vi.fn()
    render(<Live told={told} />)
    type('0,')
    type('0,5')
    expect(field().value).toBe('0,5')
    expect(told).toHaveBeenLastCalledWith(0.5)
    fireEvent.blur(field())
    expect(field().value).toBe('0.5')
    type('0.75')
    expect(told).toHaveBeenLastCalledWith(0.75)
    type('')
    expect(told).toHaveBeenLastCalledWith(null)
    expect(field().value).toBe('')
  })

  it('goes up and down by its step with the arrow keys, inside its limits', () => {
    const told = vi.fn()
    render(<Live told={told} start={1.95} />)
    fireEvent.keyDown(field(), { key: 'ArrowUp' })
    fireEvent.keyDown(field(), { key: 'ArrowUp' })
    expect(field().value).toBe('2')
    fireEvent.keyDown(field(), { key: 'ArrowDown' })
    expect(told.mock.calls.map(([v]) => v)).toEqual([2, 2, 1.95])
  })

  it('follows the value when something else changes it', () => {
    const { rerender } = render(<NumberField label="Strength" value={1} onChange={() => {}} />)
    type('1,0')
    expect(field().value).toBe('1,0')
    rerender(<NumberField label="Strength" value={0.3} onChange={() => {}} />)
    expect(field().value).toBe('0.3')
  })

  it('late: tells on Enter or when left; Escape gives it up', () => {
    const told = vi.fn()
    render(<NumberField label="Strength" value={1} late onChange={told} />)
    type('1,5')
    expect(told).not.toHaveBeenCalled()
    fireEvent.keyDown(field(), { key: 'Enter' })
    expect(told).toHaveBeenCalledExactlyOnceWith(1.5)
    type('9')
    fireEvent.keyDown(field(), { key: 'Escape' })
    fireEvent.blur(field())
    type('x')
    fireEvent.blur(field())
    expect(told).toHaveBeenCalledTimes(1)
    expect(field().value).toBe('1')
  })
})
