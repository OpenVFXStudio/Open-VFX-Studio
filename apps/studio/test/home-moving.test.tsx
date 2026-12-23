// Which picture moves on the home screen: water and a whale before the first project (first/), then the wall with their
// projects (stage/). What each draws is looked at in the app; here only that the page asks for the right one, and what for.
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { act, cleanup, render, screen, waitFor } from '@testing-library/react'

const opened: { what: string; o: any; closed: boolean }[] = []
const screenOf = (what: string) => (_: HTMLElement, o: any) => {
  const it = { what, o, closed: false }
  opened.push(it)
  queueMicrotask(() => o.onReady())
  const none = () => {}
  return { canvas: document.createElement('canvas'), show: none, reel: async () => {}, soon: none, place: none, dress: () => o.onDress(() => true), begin: none, picture: () => null, leave: async () => {}, close: () => (it.closed = true) }
}
vi.mock('../src/home/first/open', () => ({ openFirst: screenOf('sea') }))
vi.mock('../src/home/stage/stage', () => ({ openStage: screenOf('stage') }))

import { Layout } from '../src/panels/Layout'
import { SAMPLE } from '../src/home/sample'
import { useStudio } from '../src/store'

let recent: object[] = []
beforeEach(() => {
  opened.length = 0
  recent = []
  HTMLCanvasElement.prototype.getContext = (() => null) as never
  vi.stubGlobal('WebGL2RenderingContext', class {})
  vi.stubGlobal(
    'Image',
    class {
      onload?: () => void
      set src(_: string) {
        queueMicrotask(() => this.onload?.())
      }
    },
  )
  vi.stubGlobal('matchMedia', () => ({ matches: false, addEventListener() {}, removeEventListener() {} }))
  vi.stubGlobal('fetch', async (url: string) => {
    if (String(url) === '/api/project') return new Response(JSON.stringify({ error: { code: 'NoProject', message: '' } }), { status: 409 })
    return new Response(JSON.stringify(String(url) === '/api/recent' ? { projects: recent } : { agents: [], jobs: [], entries: [], runs: [], comments: [] }), { status: 200 })
  })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ project: null, dir: null })
})
const show = async () => {
  render(<Layout />)
  await waitFor(() => expect(opened.length).toBe(1))
  await act(async () => {})
}

it('a new person gets the water, with what the film says; once it slows down, its still picture', async () => {
  await show()
  const [sea] = opened
  expect([sea!.what, sea!.o.word, sea!.o.film]).toEqual(['sea', 'ACTION', SAMPLE.film])
  // It is there: no still page under it, and white words over it.
  expect(document.querySelector('.home-wall')).toBeNull()
  expect(document.querySelector('.menubar')!.hasAttribute('data-over')).toBe(true)
  act(() => sea!.o.onGiveUp('lost'))
  expect(sea!.closed).toBe(true)
  await waitFor(() => expect(document.querySelector('.home-picture')?.getAttribute('src')).toBe(SAMPLE.still))
  expect(screen.getByRole('button', { name: 'New project' })).toBeTruthy()
})

it('with a project there is their wall, never the water', async () => {
  recent = [{ dir: 'C:/work/One', name: 'One', openedAt: '2026-12-06T10:00:00Z', exists: true, fps: 24, width: 1920, height: 1080, picture: null }]
  await show()
  expect(opened.map((s) => s.what)).toEqual(['stage'])
})
