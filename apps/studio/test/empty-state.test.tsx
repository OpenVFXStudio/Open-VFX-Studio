// Empty panels say what to do next, under a glowing brand icon (DESIGN.md §1: empty panels are where the brand shows).
import { afterEach, describe, expect, it } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import { EmptyState } from '../src/panels/EmptyState'
import { VfxPanel } from '../src/panels/VfxPanel'
import { useStudio } from '../src/store'

afterEach(cleanup)

describe('EmptyState', () => {
  it('shows a decorative icon, what to do, and the action', () => {
    const { container } = render(<EmptyState icon="sparkle" text="Nothing here yet." action={<button type="button">Browse</button>} />)
    const icon = container.querySelector('.empty-icon')!
    expect(icon.getAttribute('aria-hidden')).toBe('true')
    expect(icon.querySelector('svg')).toBeTruthy()
    expect(screen.getByText('Nothing here yet.')).toBeTruthy()
    expect(screen.getByRole('button', { name: 'Browse' })).toBeTruthy()
  })

  it('is what the VFX tab shows before a clip is picked', () => {
    useStudio.setState({ lang: 'en', project: null, selection: [] as never })
    const { container } = render(<VfxPanel />)
    const box = container.querySelector('.empty-state')!
    expect(box).toBeTruthy()
    expect(box.textContent).toMatch(/clip/i)
  })
})
