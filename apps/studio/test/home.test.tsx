// The home screen (no project open): the project they were in on the wall, the others at its foot, what a new one starts from.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { Layout } from '../src/panels/Layout'
import { buildMenus } from '../src/panels/MenuBar'
import { SAMPLE } from '../src/home/sample'
import { cardThatWay, matching } from '../src/home/AllProjects'
import { lengthOf } from '../src/home/Home'
import { begin, hold } from '../src/home/opening'
import type { Recent } from '../src/home/recent'
import { useStudio } from '../src/store'

type Call = { method: string; url: string; body: any }
let calls: Call[] = []
let recent: Recent[] = []
let answer: (url: string) => Response | null = () => null
const posts = (url: string) => calls.filter((c) => c.method === 'POST' && c.url === url).map((c) => c.body)

const of = (name: string, more: Partial<Recent> = {}): Recent => ({ dir: `C:/work/${name}`, name, openedAt: '2026-12-06T10:00:00Z', exists: true, fps: 24, width: 1920, height: 1080, picture: null, ...more })
const pictured = (name: string, more: Partial<Recent> = {}) => of(name, { picture: { cover: `/media/${name}.jpg`, small: `/media/${name}-s.jpg`, moments: [], loop: null, width: 1920, height: 1080, seconds: 75, stamp: '1' }, ...more })

beforeEach(() => {
  calls = []
  recent = []
  answer = () => null
  HTMLCanvasElement.prototype.getContext = (() => null) as never
  // Pictures load at once.
  vi.stubGlobal(
    'Image',
    class {
      onload?: () => void
      set src(_: string) {
        queueMicrotask(() => this.onload?.())
      }
    },
  )
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const u = String(url)
    calls.push({ method: init?.method ?? 'GET', url: u, body: init?.body ? JSON.parse(init.body) : undefined })
    const own = answer(u)
    if (own) return own
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (u === '/api/recent') return ok({ projects: recent })
    if (u === '/api/project') return new Response(JSON.stringify({ error: { code: 'NoProject', message: 'No project is open' } }), { status: 409 })
    return ok({ agents: [], jobs: [], entries: [], runs: [], comments: [] })
  })
})
afterEach(() => {
  cleanup()
  vi.useRealTimers()
  vi.unstubAllGlobals()
  delete (window as any).ovsDesktop
  useStudio.setState({ project: null, dir: null, newProjectOpen: false, saveCopyOf: null, toast: null })
})

const page = () => within(screen.getByTestId('welcome'))
const onWall = () => [...document.querySelectorAll<HTMLElement>('.home-name')].map((e) => e.dataset.name).join(' ')
const show = async () => {
  render(<Layout />)
  await act(async () => {})
  await act(async () => {})
}

describe('the home screen', () => {
  it('while OVS opens its picture stands alone; the name and the buttons come when it is seen', async () => {
    recent = [pictured('Harbour at dawn')]
    hold()
    await show()
    const waits = () => screen.getByTestId('welcome').dataset.waits
    expect([waits(), document.querySelector('.home-picture') !== null]).toEqual(['yes', true])
    act(() => begin())
    expect(waits()).toBe('comes')
  })

  it('the first start: OPEN VFX STUDIO before a film of ours, one invitation, and every way to begin', async () => {
    await show()
    expect(onWall()).toBe('OPEN VFX STUDIO')
    expect(page().getByText('Ready for your first video?')).toBeTruthy()
    for (const name of ['New project', 'Landscape 16:9', 'Vertical 9:16', 'Square 1:1', 'Open']) expect(page().getByRole('button', { name })).toBeTruthy()
    expect(page().queryByRole('button', { name: 'Continue' })).toBeNull()
    expect(page().queryByRole('textbox')).toBeNull()
    expect(document.querySelector('.home-picture')!.getAttribute('src')).toBe(SAMPLE.cover)
    expect(document.querySelector('.menubar')!.hasAttribute('data-over')).toBe(true)
    // Nobody's project: nothing says it could be opened.
    expect(document.querySelector('.home-card')).toBeNull()
  })

  it('the project they were in is on the wall, with its facts and Continue, which opens it', async () => {
    recent = [pictured('Night voyage'), of('Sand')]
    await show()
    expect(onWall()).toBe('Night voyage')
    expect(document.querySelector('.home-picture')!.getAttribute('src')).toBe('/media/Night voyage.jpg')
    const facts = document.querySelector('.home-facts')!.textContent
    for (const f of ['1:15', '1920×1080', '24 fps']) expect(facts).toContain(f)
    // White words over a picture, the title bar's too.
    expect(document.querySelector('.menubar')!.hasAttribute('data-over')).toBe(true)
    fireEvent.click(page().getByRole('button', { name: 'Continue' }))
    await waitFor(() => expect(posts('/api/project/open')).toEqual([{ dir: 'C:/work/Night voyage' }]))
  })

  it('another project under the pointer comes onto the wall after a moment, its facts at the same time, and stays', async () => {
    recent = [pictured('Night voyage'), of('Sand', { fps: 60, width: 1080, height: 1080 })]
    await show()
    vi.useFakeTimers()
    const card = page().getByRole('button', { name: /^Sand/ })
    fireEvent.pointerEnter(card)
    act(() => void vi.advanceTimersByTime(100))
    expect(onWall()).toBe('Night voyage')
    act(() => void vi.advanceTimersByTime(150))
    expect(onWall()).toBe('Sand')
    expect(document.querySelector('.home-facts')!.textContent).toContain('1080×1080')
    expect(document.querySelector('.home-facts')!.textContent).toContain('60 fps')
    expect(card.getAttribute('aria-current')).toBe('true')
    fireEvent.pointerLeave(card)
    act(() => void vi.advanceTimersByTime(1000))
    expect(onWall()).toBe('Sand')
    // It has no picture yet: a dark wall in the opening's blue light, white words.
    expect(document.querySelector('.menubar')!.hasAttribute('data-over')).toBe(true)
  })

  it('passing over a card quickly changes nothing; a click on it opens that one at once', async () => {
    recent = [of('One'), of('Two')]
    await show()
    const card = page().getByRole('button', { name: /^Two/ })
    fireEvent.pointerEnter(card)
    fireEvent.pointerLeave(card)
    await new Promise((r) => setTimeout(r, 260))
    expect(onWall()).toBe('One')
    fireEvent.click(card)
    await waitFor(() => expect(posts('/api/project/open')).toEqual([{ dir: 'C:/work/Two' }]))
  })

  it('New project under the pointer brings the green back; the pointer gone, the project returns', async () => {
    recent = [pictured('Night voyage')]
    await show()
    vi.useFakeTimers()
    const make = page().getByRole('button', { name: 'New project' })
    fireEvent.pointerEnter(make)
    act(() => void vi.advanceTimersByTime(220))
    expect(onWall()).toBe('Next video')
    expect(document.querySelector('.home-picture')).toBeNull()
    fireEvent.pointerLeave(make)
    act(() => void vi.advanceTimersByTime(300))
    expect(onWall()).toBe('Night voyage')
    fireEvent.click(make)
    expect(useStudio.getState().newProjectOpen).toBe(true)
  })

  it('the arrow keys go along the projects, Enter opens the one on the wall', async () => {
    recent = [of('One'), of('Two')]
    await show()
    fireEvent.keyDown(document.body, { key: 'ArrowRight' })
    expect(onWall()).toBe('Two')
    expect(document.activeElement).toBe(page().getByRole('button', { name: /^Two/ }))
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowLeft' })
    expect(onWall()).toBe('One')
    ;(document.activeElement as HTMLElement).blur()
    fireEvent.keyDown(document.body, { key: 'Enter' })
    await waitFor(() => expect(posts('/api/project/open')).toEqual([{ dir: 'C:/work/One' }]))
  })

  it('a drive that has not answered is no reason to grey a project out, here or in File', async () => {
    recent = [of('Away', { exists: null })]
    await show()
    expect(page().getByRole('button', { name: 'Continue' })).toBeTruthy()
    expect(buildMenus(useStudio.getState(), recent)[0]!.entries.some((x) => typeof x === 'object' && 'label' in x && x.label === 'Away')).toBe(true)
  })

  it('reads the list again when the core says it changed, and keeps what it had when that fails', async () => {
    recent = [of('One')]
    await show()
    recent = [of('Two'), of('One')]
    act(() => useStudio.getState().handleEvent({ type: 'recent' }))
    await waitFor(() => expect(onWall()).toBe('Two'))
    answer = (u) => (u === '/api/recent' ? new Response('no', { status: 500 }) : null)
    act(() => useStudio.getState().handleEvent({ type: 'recent' }))
    await new Promise((r) => setTimeout(r, 20))
    expect(onWall()).toBe('Two')
  })
})

describe('a project’s menu', () => {
  const menuOf = (name: RegExp) => {
    fireEvent.contextMenu(page().getByRole('button', { name }))
    return within(screen.getByRole('menu'))
  }
  it('opens, shows in its folder, saves a copy and takes off the list', async () => {
    ;(window as any).ovsDesktop = { shell: 'electron', pick: async () => [], reveal: vi.fn(async () => true) }
    recent = [of('One'), of('Two')]
    await show()
    expect(menuOf(/^Two/).getAllByRole('menuitem').map((x) => x.textContent)).toEqual(['Open', 'Show in folder', 'Save a copy…', 'Remove from list'])
    fireEvent.click(screen.getByRole('menuitem', { name: 'Show in folder' }))
    expect((window as any).ovsDesktop.reveal).toHaveBeenCalledWith('C:/work/Two')
    menuOf(/^Two/)
    fireEvent.click(screen.getByRole('menuitem', { name: 'Save a copy…' }))
    expect(useStudio.getState().saveCopyOf).toEqual({ dir: 'C:/work/Two', name: 'Two' })
    act(() => useStudio.getState().setSaveCopyOf(null))
    menuOf(/^Two/)
    recent = [of('One')]
    fireEvent.click(screen.getByRole('menuitem', { name: 'Remove from list' }))
    await waitFor(() => expect(page().queryByRole('button', { name: /^Two/ })).toBeNull())
    expect(posts('/api/recent/remove')).toEqual([{ dir: 'C:/work/Two' }])
  })

  it('one whose folder is gone says so; it can be found again or taken off the list, never opened', async () => {
    const pick = vi.fn(async () => ['D:/new/Gone'])
    ;(window as any).ovsDesktop = { shell: 'electron', pick }
    recent = [of('Gone', { exists: false }), of('One')]
    await show()
    expect(document.querySelector('.home-facts')!.textContent).toBe('Moved or deleted')
    fireEvent.click(page().getByRole('button', { name: /^Gone/ }))
    expect(within(screen.getByRole('menu')).getAllByRole('menuitem').map((x) => x.textContent)).toEqual(['Find', 'Remove from list'])
    fireEvent.click(screen.getByRole('menuitem', { name: 'Find' }))
    await waitFor(() => expect(posts('/api/recent/find')).toEqual([{ dir: 'C:/work/Gone', to: 'D:/new/Gone' }]))
    expect(posts('/api/project/open')).toEqual([])
    // Another project is in that folder: said in words.
    answer = (u) => (u === '/api/recent/find' ? new Response(JSON.stringify({ error: { code: 'OtherProject', message: 'x' } }), { status: 409 }) : null)
    fireEvent.click(page().getByRole('button', { name: 'Find' }))
    await waitFor(() => expect(useStudio.getState().toast).toBe('That folder holds another project.'))
  })
})

describe('many projects', () => {
  it('the row holds what fits, Show all the rest; from a dozen on they can be searched', async () => {
    recent = Array.from({ length: 30 }, (_, i) => of(`P${i + 1}`))
    await show()
    expect(document.querySelectorAll('.home-shelf .home-card').length).toBeLessThan(6)
    fireEvent.click(page().getByRole('button', { name: /Show all/ }))
    const all = within(screen.getByRole('region', { name: 'Projects' }))
    expect(all.getAllByRole('listitem')).toHaveLength(30)
    const field = all.getByRole('searchbox', { name: 'Search projects' })
    expect(document.activeElement).toBe(field)
    fireEvent.change(field, { target: { value: 'p12' } })
    expect(all.getAllByRole('listitem')).toHaveLength(1)
    fireEvent.change(field, { target: { value: 'nothing like it' } })
    expect(all.getByRole('status').textContent).toBe('No project with that name')
    fireEvent.keyDown(field, { key: 'Escape' })
    expect(screen.queryByRole('region', { name: 'Projects' })).toBeNull()
    expect((document.activeElement as HTMLElement).textContent).toContain('Show all')
  })
  it('finds by name or folder, all the words, without case or accents', () => {
    const list = [of('Été à Nice'), of('Winter cabin', { dir: 'D:/films/2026/Cabin' })]
    expect(matching(list, 'ete').map((r) => r.name)).toEqual(['Été à Nice'])
    expect(matching(list, '2026 cabin').map((r) => r.name)).toEqual(['Winter cabin'])
    expect(matching(list, ' ')).toHaveLength(2)
  })
  it('the arrows up and down go to the nearest card of the next row', () => {
    const at = (left: number, top: number) => Object.assign(document.createElement('button'), { getBoundingClientRect: () => ({ left, top, width: 100, height: 100 }) }) as unknown as HTMLElement
    const [a, b, c, d] = [at(0, 0), at(120, 0), at(0, 150), at(120, 150)] as [HTMLElement, HTMLElement, HTMLElement, HTMLElement]
    expect(cardThatWay([a, b, c, d], b, 'ArrowDown')).toBe(d)
    expect(cardThatWay([a, b, c, d], c, 'ArrowUp')).toBe(a)
    expect(cardThatWay([a, b, c, d], a, 'ArrowUp')).toBeNull()
    expect(cardThatWay([a, b, c, d], null, 'ArrowDown')).toBe(a)
  })
})

it('writes a video’s length as a clock does', () => {
  expect([0, 48, 130, 3723].map(lengthOf)).toEqual(['0:00', '0:48', '2:10', '1:02:03'])
})
