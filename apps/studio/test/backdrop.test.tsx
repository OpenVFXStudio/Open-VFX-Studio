// A dialog closes by a press behind it, never by one that began in the dialog (ui/Backdrop.tsx).
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { afterEach, beforeEach, expect, it } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { useStudio } from '../src/store'
import { askConfirm, ConfirmDialog } from '../src/ui/ConfirmDialog'
import { clean, press, release } from './pressed'

beforeEach(clean)
afterEach(cleanup)

/** Pressed on `from`, let go on `to`: the browser's click is on what holds both. */
function pull(from: Element, to: Element) {
  press(from)
  release(to)
  let both = from
  while (!both.contains(to)) both = both.parentElement!
  fireEvent.click(both)
}

it('text marked with the mouse and let go outside the dialog does not close it', () => {
  useStudio.setState({ lang: 'en' })
  void askConfirm('Sure?', 'Yes')
  render(<ConfirmDialog />)
  const dialog = screen.getByRole('dialog')
  const behind = dialog.parentElement!
  pull(screen.getByText('Sure?'), behind)
  expect(useStudio.getState().confirm).toBeTruthy()
  pull(dialog, dialog)
  expect(useStudio.getState().confirm).toBeTruthy()
  pull(behind, behind)
  expect(useStudio.getState().confirm).toBeNull()
})

it('every dialog has this one backdrop', () => {
  const src = join(import.meta.dirname, '../src')
  const files = readdirSync(src, { recursive: true, encoding: 'utf8' }).filter((f) => f.endsWith('.tsx'))
  const having = (text: string | RegExp) => files.filter((f) => readFileSync(join(src, f), 'utf8').match(text)).map((f) => f.replace(/\\/g, '/'))
  expect(having('"dialog-backdrop"')).toEqual(['ui/Backdrop.tsx'])
  // The control editor fills the viewer: nothing of it is beside it.
  expect(having(/ aria-modal="true"/).filter((f) => !having('<Backdrop ').includes(f))).toEqual(['preview/ControlEditor.tsx'])
})
