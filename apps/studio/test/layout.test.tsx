import { afterEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { Layout } from '../src/panels/Layout'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

afterEach(cleanup)

describe('studio layout', () => {
  it('has the preview, side panel tabs, timeline and project bar mount points once a project is open', () => {
    const fx = buildFixture()
    HTMLCanvasElement.prototype.getContext = (() => null) as never
    useStudio.setState({ project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId })
    render(<Layout />)
    for (const id of ['preview-panel', 'side-panel', 'timeline-panel', 'project-bar']) expect(screen.getByTestId(id)).toBeTruthy()
    for (const t of ['media', 'edits', 'history', 'jobs']) fireEvent.click(screen.getByTestId(`tab-${t}`)), expect(screen.getByTestId(`tab-panel-${t}`)).toBeTruthy()
    // Six tabs: Properties has its own card under them (properties-card.test.tsx).
    expect(screen.getAllByRole('tab').map((t) => t.dataset.testid)).toEqual(['tab-media', 'tab-generate', 'tab-vfx', 'tab-edits', 'tab-history', 'tab-jobs'])
    expect(screen.getByTestId('btn-render')).toBeTruthy()
    expect(screen.getAllByRole('menuitem').map((m) => m.textContent)).toEqual(['File', 'Edit', 'Clip', 'Help'])
    useStudio.setState({ project: null, sequences: new Map(), currentSequence: null })
  })

  // The user's call, 2026-12-10: the side panel runs the full height of the window, top to bottom; the timeline sits
  // under the preview only, so the Generate form and its guides are never cut off where the timeline starts.
  it('the side panel spans both rows; the timeline sits under the preview only', async () => {
    const { existsSync, readFileSync } = await import('node:fs')
    const { dirname, join } = await import('node:path')
    let dir = process.cwd()
    while (!existsSync(join(dir, 'apps/studio/src/styles.css')) && dirname(dir) !== dir) dir = dirname(dir)
    const css = readFileSync(join(dir, 'apps/studio/src/styles.css'), 'utf8')
    const rule = (sel: string) => {
      const re = new RegExp(`(?:^|\\n)${sel.replace(/[.]/g, '\\.')}\\s*\\{([^}]*)\\}`, 'g')
      return [...css.matchAll(re)].map((x) => x[1]).join(';')
    }
    expect(rule('.grid')).toMatch(/grid-template-areas:\s*'preview side'\s*'timeline side'/)
    expect(rule('.grid')).toMatch(/grid-template-rows:\s*minmax\(0, 1fr\) clamp\(160px, calc\(var\(--tl-share, 0\.4\) \* 100vh\), calc\(100% - 208px\)\)/)
    expect(rule('.panel.preview')).toMatch(/grid-area:\s*preview/)
    expect(rule('.side-column')).toMatch(/grid-area:\s*side/)
    expect(rule('.panel.timeline')).toMatch(/grid-area:\s*timeline/)
    // Nothing else puts the timeline across both columns.
    expect(css).not.toMatch(/\.timeline\s*\{[^}]*grid-column/)
    // The side panel never scrolls itself (only its tab body does), so a scroll into view cannot hide its tabs.
    expect(rule('.side')).toMatch(/overflow:\s*clip/)

    const fx = buildFixture()
    HTMLCanvasElement.prototype.getContext = (() => null) as never
    useStudio.setState({ project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId })
    render(<Layout />)
    const grid = document.querySelector('main.grid')!
    expect([...grid.children].map((c) => (c as HTMLElement).dataset.testid)).toEqual(['preview-panel', 'side-column', 'timeline-split', 'timeline-panel'])
    expect(screen.getByTestId('side-panel').classList.contains('side')).toBe(true)
    useStudio.setState({ project: null, sequences: new Map(), currentSequence: null })
  })

  // The drifting light behind the studio is blurred past the window's edges, so the studio's content is taller than
  // the window. With `overflow: hidden` a focus or scroll into view could still scroll it, pushing the title bar out
  // of sight until something scrolled it back; `clip` cannot be scrolled at all.
  it('the studio itself never scrolls', async () => {
    const { existsSync, readFileSync } = await import('node:fs')
    const { dirname, join } = await import('node:path')
    let dir = process.cwd()
    while (!existsSync(join(dir, 'apps/studio/src/styles.css')) && dirname(dir) !== dir) dir = dirname(dir)
    const css = readFileSync(join(dir, 'apps/studio/src/styles.css'), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '')
    const studio = [...css.matchAll(/(?:^|\n)\.studio\s*\{([^}]*)\}/g)].map((x) => x[1]).join(';')
    expect(studio).toMatch(/overflow:\s*clip/)
    expect(studio).not.toMatch(/overflow:\s*(hidden|auto|scroll)/)
  })

  // Seen in the real app in Korean: the number field took the room and "px", "dB", "/s" broke onto two lines.
  it('a Properties unit stays on one line beside its number', async () => {
    const { existsSync, readFileSync } = await import('node:fs')
    const { dirname, join } = await import('node:path')
    let dir = process.cwd()
    while (!existsSync(join(dir, 'apps/studio/src/styles.css')) && dirname(dir) !== dir) dir = dirname(dir)
    const css = readFileSync(join(dir, 'apps/studio/src/styles.css'), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '')
    const unit = [...css.matchAll(/(?:^|\n)\.prop-unit\s*\{([^}]*)\}/g)].map((x) => x[1]).join(';')
    expect(unit).toMatch(/white-space:\s*nowrap/)
    expect(unit).toMatch(/flex:\s*none/)
  })

  it('the highlight under the chosen tab takes the tab’s width again when the language changes', () => {
    // jsdom lays nothing out: a tab is as wide as its word.
    const width = vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockImplementation(function (this: HTMLElement) {
      return (this.textContent ?? '').length
    })
    try {
      const fx = buildFixture()
      HTMLCanvasElement.prototype.getContext = (() => null) as never
      useStudio.setState({ project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId, lang: 'en', tab: 'media' })
      const { container } = render(<Layout />)
      const w = () => (container.querySelector('.tab-thumb') as HTMLElement).style.getPropertyValue('--w')
      expect(w()).toBe('5px')
      act(() => useStudio.setState({ lang: 'ko' }))
      expect(w()).toBe('3px')
    } finally {
      width.mockRestore()
      useStudio.setState({ project: null, sequences: new Map(), currentSequence: null, lang: 'en' })
    }
  })

  it('shows the conflict toast', () => {
    useStudio.getState().showToast('Someone else changed this; your edit was not applied.')
    render(<Layout />)
    expect(screen.getByTestId('toast').textContent).toBe('Someone else changed this; your edit was not applied.')
    useStudio.getState().dismissToast()
  })
})
