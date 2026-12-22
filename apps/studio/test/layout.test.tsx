import { afterEach, describe, expect, it } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { Layout } from '../src/panels/Layout'
import { TOAST_CONFLICT, useStudio } from '../src/store'
import { buildFixture } from './fixtures'

afterEach(cleanup)

describe('studio layout', () => {
  it('has the preview, side panel tabs, timeline and project bar mount points once a project is open', () => {
    const fx = buildFixture()
    HTMLCanvasElement.prototype.getContext = (() => null) as never
    useStudio.setState({ project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId })
    render(<Layout />)
    for (const id of ['preview-panel', 'side-panel', 'timeline-panel', 'project-bar']) expect(screen.getByTestId(id)).toBeTruthy()
    for (const t of ['generate', 'captions', 'edits', 'media']) fireEvent.click(screen.getByTestId(`tab-${t}`)), expect(screen.getByTestId(`tab-panel-${t}`)).toBeTruthy()
    expect(screen.getByTestId('btn-render')).toBeTruthy()
    expect(screen.getAllByRole('menuitem').map((m) => m.textContent)).toEqual(['File', 'Edit', 'Clip', 'Playback', 'View', 'Help'])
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

  it('shows the conflict toast', () => {
    useStudio.getState().showToast(TOAST_CONFLICT)
    render(<Layout />)
    expect(screen.getByTestId('toast').textContent).toBe(TOAST_CONFLICT)
    useStudio.getState().dismissToast()
  })
})
