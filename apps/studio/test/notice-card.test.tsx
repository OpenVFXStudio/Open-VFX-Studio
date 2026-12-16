// Notices (DESIGN.md §5): cards of one width stacked at the top right, one line each; what does not fit on the line, and
// any detail, opens with Show more.
import { afterEach, describe, expect, it } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { NoticeCard } from '../src/ui/NoticeCard'
import { useStudio } from '../src/store'

afterEach(cleanup)

let dir = process.cwd()
while (!existsSync(join(dir, 'apps/studio/src/styles.css')) && dirname(dir) !== dir) dir = dirname(dir)
const css = readFileSync(join(dir, 'apps/studio/src/styles.css'), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '')
const rule = (sel: string) =>
  [...css.matchAll(/(^|\n|\})\s*([^{}@]+?)\s*\{([^{}]*)\}/g)]
    .filter((m) => m[2]!.split(',').map((s) => s.trim().replace(/\s+/g, ' ')).includes(sel))
    .map((m) => m[3])
    .join(';')

describe('NoticeCard', () => {
  it('is one line with its answers; its detail opens with Show more and closes with Show less', () => {
    useStudio.setState({ lang: 'en' })
    render(
      <NoticeCard label="Recovery" tone="error" text="Open VFX Studio closed unexpectedly." actions={<button type="button">Dismiss</button>}>
        <p>My video.mp4 stopped at 60%</p>
      </NoticeCard>,
    )
    const card = screen.getByRole('region', { name: 'Recovery' })
    expect(card.classList.contains('notice')).toBe(true)
    expect(card.querySelector('.notice-text')?.textContent).toBe('Open VFX Studio closed unexpectedly.')
    expect(screen.queryByText('My video.mp4 stopped at 60%')).toBeNull()
    const more = screen.getByRole('button', { name: 'Show more' })
    expect(more.getAttribute('aria-expanded')).toBe('false')
    fireEvent.click(more)
    expect(screen.getByText('My video.mp4 stopped at 60%')).toBeTruthy()
    expect(card.classList.contains('open')).toBe(true)
    fireEvent.click(screen.getByRole('button', { name: 'Show less' }))
    expect(screen.queryByText('My video.mp4 stopped at 60%')).toBeNull()
  })

  it('can start open (work to pick up shows at once)', () => {
    useStudio.setState({ lang: 'en' })
    render(<NoticeCard label="Recovery" tone="error" text="x" actions={null} defaultOpen><p>y</p></NoticeCard>)
    expect(screen.getByText('y')).toBeTruthy()
    expect(screen.getByRole('button', { name: 'Show less' })).toBeTruthy()
  })

  it('has no Show more when the line holds everything', () => {
    useStudio.setState({ lang: 'en' })
    render(<NoticeCard label="Update" tone="ask" text="OVS 0.2.0 is ready." actions={<button type="button">Later</button>} />)
    expect(screen.queryByRole('button', { name: 'Show more' })).toBeNull()
    expect(screen.getByRole('region', { name: 'Update' }).classList.contains('ask')).toBe(true)
  })

  it('says Show more and Show less in Korean', () => {
    useStudio.setState({ lang: 'ko' })
    render(<NoticeCard label="복구" tone="error" text="x" actions={null}><p>y</p></NoticeCard>)
    fireEvent.click(screen.getByRole('button', { name: '펼치기' }))
    expect(screen.getByRole('button', { name: '접기' })).toBeTruthy()
  })

  it('every card has the same width, and its line ends with … until it is opened', () => {
    const card = rule('.notices .notice')
    expect(card).toMatch(/width:\s*min\(/)
    expect(card).not.toMatch(/max-content/)
    const text = rule('.notice-text')
    expect(text).toMatch(/white-space:\s*nowrap/)
    expect(text).toMatch(/text-overflow:\s*ellipsis/)
    expect(rule('.notice.open .notice-text')).toMatch(/white-space:\s*normal/)
    // In the editor they start under the side panel's tabs, which stay in sight.
    expect(rule('.notices.below-tabs')).toMatch(/top:/)
  })
})
