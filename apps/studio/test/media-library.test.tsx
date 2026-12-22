// The media library's list: folders, order, choosing several, unused and missing files, finding files that moved, and
// that only the lines in sight are drawn.
// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import * as P from '@ovs/project'
import type { Asset } from '@ovs/project'
import { inSight, placed, rowsOf, sorted, tilesOf, useLibrary } from '../src/mediaLibrary'
import { draggedIds, HoverVideo, MediaPanel } from '../src/panels/MediaPanel'
import { HUMAN, useStudio } from '../src/store'

const asset = (id: string, path: string, o: Partial<Asset> = {}): Asset => ({ id, path, kind: 'video', durationFrames: 300, srcFps: 30, width: 1920, height: 1080, hasAudio: true, vfr: false, proxy: null, meta: {}, ...o })
const ASSETS = [asset('b', 'b2.mp4'), asset('c', 'b10.mp4', { durationFrames: 90 }), asset('s', 'a.wav', { kind: 'audio', width: undefined, height: undefined }), asset('g', 'D:/gone/z.mp4', { missing: true })]

let calls: { url: string; body: unknown }[]
let relink: unknown
let ops: ReturnType<typeof vi.fn>
const names = () => screen.getAllByTestId('media-item').map((li) => li.querySelector('.media-name')!.textContent)
const itemOf = (name: string) => screen.getAllByTestId('media-item').find((li) => li.querySelector('.media-name')!.textContent === name)!
const chosen = () => screen.getAllByTestId('media-item').filter((li) => li.getAttribute('aria-selected') === 'true').map((li) => li.querySelector('.media-name')!.textContent)
const menuItem = (name: string) => fireEvent.click([...screen.getByRole('menu').querySelectorAll('[role^=menuitem]')].find((x) => x.querySelector('.menu-label')!.textContent === name)!)
const pickIn = (button: RegExp, name: string) => {
  fireEvent.click(screen.getByRole('button', { name: button }))
  menuItem(name)
}
const sent = (url: string) => calls.filter((c) => c.url === url).map((c) => c.body)
function open(assets: Asset[], bins?: P.Bin[]) {
  const { project, sequence } = P.createProject('T')
  useStudio.setState({ project: { ...project, assets: Object.fromEntries(assets.map((a) => [a.id, a])), ...(bins ? { bins } : {}) }, sequences: new Map([[sequence.id, sequence]]), currentSequence: sequence.id, dir: 'C:/v', jobs: [], toast: null, lang: 'en', recipeView: null })
}

beforeEach(() => {
  calls = []
  relink = null
  vi.stubGlobal('fetch', async (url: string, init?: { body?: string }) => {
    const path = String(url).replace(/^https?:\/\/[^/]+/, '')
    calls.push({ url: path, body: init?.body ? JSON.parse(init.body) : undefined })
    const answer =
      path === '/api/media/check' ? { used: { b: 2 }, missing: ['g'] } : path === '/api/media/remove' ? { removed: (JSON.parse(init!.body!) as { assets: string[] }).assets } : path === '/api/media/relink' ? relink : { token: 't' }
    return new Response(JSON.stringify(answer), { status: 200, headers: { 'content-type': 'application/json' } })
  })
  ops = vi.fn(async () => undefined)
  useStudio.setState({ applyLocal: ops as never })
  useLibrary.setState({ sort: 'added', desc: false, look: 'list', inside: null, show: 'all', shut: [], chosen: [], cursor: null, anchor: null, naming: null, checked: null, relink: null })
  open(ASSETS)
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

describe('order and what shows', () => {
  it('sorts by name (numbers as numbers), length and kind; the same again turns it round', () => {
    render(<MediaPanel />)
    expect(names()).toEqual(['b2.mp4', 'b10.mp4', 'a.wav', 'z.mp4'])
    pickIn(/^Order/, 'Name')
    expect(names()).toEqual(['a.wav', 'b2.mp4', 'b10.mp4', 'z.mp4'])
    pickIn(/^Order/, 'Name')
    expect(names()).toEqual(['z.mp4', 'b10.mp4', 'b2.mp4', 'a.wav'])
    pickIn(/^Order/, 'Length')
    expect(names()[0]).toBe('b10.mp4')
    expect(sorted(ASSETS, 'kind', false).map((a) => a.id)).toEqual(['b', 'c', 'g', 's'])
  })

  it('Unused asks the core, and takes all of them out of the project in one go', async () => {
    render(<MediaPanel />)
    pickIn(/^Show:/, 'Unused')
    await waitFor(() => expect(names()).toEqual(['b10.mp4', 'a.wav', 'z.mp4']))
    fireEvent.click(screen.getByRole('button', { name: 'Remove all' }))
    await waitFor(() => expect(sent('/api/media/remove')).toEqual([{ assets: ['c', 's', 'g'], actor: HUMAN }]))
    await waitFor(() => expect(useStudio.getState().toast).toBe('3 files removed from the project. They stay on the disk.'))
  })

  it('missing files are said, and shown alone', () => {
    render(<MediaPanel />)
    fireEvent.click(within(screen.getByText('1 file is missing.').parentElement!).getByRole('button', { name: 'Show' }))
    expect(names()).toEqual(['z.mp4'])
  })
})

describe('choosing', () => {
  it('a click, Ctrl, Shift, Ctrl+A and Escape', () => {
    render(<MediaPanel />)
    fireEvent.click(itemOf('b2.mp4'))
    fireEvent.click(itemOf('a.wav'), { shiftKey: true })
    expect(chosen()).toEqual(['b2.mp4', 'b10.mp4', 'a.wav'])
    fireEvent.click(itemOf('b10.mp4'), { ctrlKey: true })
    expect(chosen()).toEqual(['b2.mp4', 'a.wav'])
    expect(screen.getByRole('status').textContent).toBe('2 selected')
    fireEvent.keyDown(itemOf('a.wav'), { key: 'a', ctrlKey: true })
    expect(chosen()).toHaveLength(4)
    fireEvent.keyDown(itemOf('a.wav'), { key: 'Escape' })
    expect(chosen()).toEqual([])
    fireEvent.keyDown(itemOf('b2.mp4'), { key: 'ArrowDown' })
    expect(chosen()).toEqual(['b10.mp4'])
  })

  it('Delete takes the chosen ones out of the project and does not reach the timeline', async () => {
    const behind = vi.fn()
    window.addEventListener('keydown', behind)
    render(<MediaPanel />)
    fireEvent.click(itemOf('b10.mp4'))
    fireEvent.click(itemOf('a.wav'), { ctrlKey: true })
    fireEvent.keyDown(itemOf('a.wav'), { key: 'Delete' })
    window.removeEventListener('keydown', behind)
    expect(behind).not.toHaveBeenCalled()
    await waitFor(() => expect(sent('/api/media/remove')).toEqual([{ assets: ['c', 's'], actor: HUMAN }]))
  })

  it('the focus goes to the next line, so a second Delete stays in the list', async () => {
    render(<MediaPanel />)
    itemOf('b10.mp4').focus()
    fireEvent.keyDown(itemOf('b10.mp4'), { key: 'Delete' })
    await waitFor(() => expect(sent('/api/media/remove')).toHaveLength(1))
    act(() => useStudio.setState((s) => ({ project: { ...s.project!, assets: Object.fromEntries(ASSETS.filter((a) => a.id !== 'c').map((a) => [a.id, a])) } })))
    await waitFor(() => expect(document.activeElement).toBe(itemOf('a.wav')))
  })

  it('several dragged, or added with Enter, go one after another', () => {
    render(<MediaPanel />)
    fireEvent.click(itemOf('b2.mp4'))
    fireEvent.click(itemOf('b10.mp4'), { shiftKey: true })
    const data = new Map<string, string>()
    fireEvent.dragStart(itemOf('b10.mp4'), { dataTransfer: { setData: (k: string, v: string) => data.set(k, v), effectAllowed: '' } })
    expect(draggedIds({ getData: (k: string) => data.get(k) ?? '' })).toEqual(['b', 'c'])
    fireEvent.keyDown(itemOf('b10.mp4'), { key: 'Enter' })
    const added = (ops.mock.calls[0]![0] as P.Op[]).flatMap((o) => (o.op === 'addItem' && o.item.type === 'clip' ? [[o.item.asset, o.item.start]] : []))
    expect(added).toEqual([['b', 0], ['c', 300]])
  })
})

describe('folders', () => {
  const bins = [{ id: 'x', name: 'Interviews', assets: ['c'] }, { id: 'y', name: 'B-roll', assets: [] }]

  it('stand first by name with the files of the open ones; a click closes one', () => {
    open(ASSETS, bins)
    render(<MediaPanel />)
    expect(screen.getAllByTestId('media-folder').map((f) => f.getAttribute('aria-label'))).toEqual(['B-roll: 0 files', 'Interviews: 1 file'])
    expect(names()).toEqual(['b10.mp4', 'b2.mp4', 'a.wav', 'z.mp4'])
    fireEvent.click(screen.getAllByTestId('media-folder')[1]!)
    expect(names()).toEqual(['b2.mp4', 'a.wav', 'z.mp4'])
  })

  it('files are moved by the menu and by dragging', () => {
    open(ASSETS, bins)
    render(<MediaPanel />)
    fireEvent.contextMenu(itemOf('a.wav'))
    menuItem('Move to folder…')
    menuItem('Interviews')
    expect(ops).toHaveBeenLastCalledWith([{ op: 'editBins', put: [{ asset: 's', bin: 'x' }] }])
    const dataTransfer = { types: ['application/x-ovs-asset'], getData: (k: string) => (k === 'application/x-ovs-asset' ? 'c' : ''), dropEffect: '' }
    fireEvent.dragOver(itemOf('b2.mp4'), { dataTransfer })
    fireEvent.drop(itemOf('b2.mp4'), { dataTransfer })
    // Onto a file in no folder: out of its own.
    expect(ops).toHaveBeenLastCalledWith([{ op: 'editBins', put: [{ asset: 'c', bin: null }] }])
  })

  it('a new one takes the chosen files, and its name is typed in place', () => {
    render(<MediaPanel />)
    fireEvent.click(itemOf('a.wav'))
    fireEvent.click(screen.getByRole('button', { name: 'New folder' }))
    const [op] = ops.mock.calls[0]![0] as [Extract<P.Op, { op: 'editBins' }>]
    expect(op.bins![0]!.name).toBe('New folder')
    expect(op.put).toEqual([{ asset: 's', bin: op.bins![0]!.id }])
    cleanup()
    open(ASSETS, [{ id: op.bins![0]!.id, name: 'New folder', assets: ['s'] }])
    render(<MediaPanel />)
    const field = screen.getByRole('textbox', { name: 'Folder name' })
    fireEvent.change(field, { target: { value: ' Music ' } })
    fireEvent.keyDown(field, { key: 'Enter' })
    expect(ops).toHaveBeenLastCalledWith([{ op: 'editBins', bins: [{ id: op.bins![0]!.id, name: 'Music' }] }])
  })
})

describe('a missing file', () => {
  it('is asked for; what differs and what else was found is said before anything changes', async () => {
    relink = { found: { asset: 'g', name: 'z.mp4', path: 'E:/new/z.mp4', differs: [{ code: 'length', was: 300, now: 90 }, { code: 'short', clips: 2 }] }, others: [{ asset: 'h', name: 'y.mp4', path: 'E:/new/y.mp4', differs: [] }] }
    render(<MediaPanel />)
    const find = screen.getByRole('button', { name: 'Find' })
    find.focus()
    fireEvent.click(find)
    const ask = await screen.findByRole('dialog', { name: 'Find a missing file' })
    fireEvent.change(within(ask).getByRole('textbox'), { target: { value: '"E:/new/z.mp4"' } })
    fireEvent.click(within(ask).getByRole('button', { name: 'Next' }))
    const d = await screen.findByText('Its length is 0:03, not 0:10.')
    const dialog = d.closest<HTMLElement>('[role=dialog]')!
    expect(dialog.textContent).toContain('2 clips go past its end')
    expect(dialog.textContent).toContain('y.mp4')
    expect(sent('/api/media/relink')).toEqual([{ asset: 'g', path: 'E:/new/z.mp4', actor: HUMAN }])
    const use = within(dialog).getByRole('button', { name: 'Use this file' })
    use.focus()
    fireEvent.click(use)
    await waitFor(() => expect(sent('/api/media/relink')[1]).toEqual({ asset: 'g', path: 'E:/new/z.mp4', apply: true, others: true, actor: HUMAN }))
    await waitFor(() => expect(useStudio.getState().toast).toBe('2 files in place.'))
    // The keyboard is back where it was.
    await waitFor(() => expect(document.activeElement).toBe(find))
  })

  it('the same file elsewhere goes in at once', async () => {
    relink = { found: { asset: 'g', name: 'z.mp4', path: 'E:/z.mp4', differs: [] }, others: [] }
    vi.stubGlobal('ovsDesktop', { pick: async () => ['E:/z.mp4'] })
    render(<MediaPanel />)
    fireEvent.click(screen.getByRole('button', { name: 'Find' }))
    await waitFor(() => expect(useStudio.getState().toast).toBe('File in place.'))
    expect(sent('/api/media/relink')).toHaveLength(2)
    expect(screen.queryByRole('dialog')).toBeNull()
  })
})

describe('tiles', () => {
  const bins = [{ id: 'x', name: 'Interviews', assets: ['c'] }, { id: 'y', name: 'B-roll', assets: [] }]
  const by = { sort: 'added' as const, desc: false }
  const ids = (inside: string | null, flat = false) => tilesOf(ASSETS, bins, { ...by, inside }, flat).map((r) => r.id)

  it('folders come first; inside one are its files; a search looks through all of them', () => {
    expect(ids(null)).toEqual(['y', 'x', 'b', 's', 'g'])
    expect(ids('x')).toEqual(['c'])
    expect(ids('x', true)).toEqual(['b', 'c', 's', 'g'])
    // Its folder is gone (undo): back at the top.
    expect(ids('gone')).toEqual(['y', 'x', 'b', 's', 'g'])
  })

  const bag = (id: string) => ({ types: ['application/x-ovs-asset'], getData: (k: string) => (k === 'application/x-ovs-asset' ? id : ''), dropEffect: '' })

  it('a folder opens with two clicks or Enter; the path goes back up and takes files out', () => {
    useLibrary.setState({ look: 'tiles' })
    open(ASSETS, bins)
    render(<MediaPanel />)
    const folder = () => screen.getByRole('option', { name: 'Interviews: 1 file' })
    fireEvent.click(folder())
    expect(names()).toEqual(['b2.mp4', 'a.wav', 'z.mp4'])
    fireEvent.doubleClick(folder())
    expect(names()).toEqual(['b10.mp4'])
    const path = screen.getByRole('navigation', { name: 'Folder' })
    expect(path.textContent).toContain('Interviews')
    fireEvent.drop(path, { dataTransfer: bag('c') })
    expect(ops).toHaveBeenLastCalledWith([{ op: 'editBins', put: [{ asset: 'c', bin: null }] }])
    fireEvent.click(within(path).getByRole('button', { name: 'All media' }))
    expect(names()).toEqual(['b2.mp4', 'a.wav', 'z.mp4'])
    fireEvent.keyDown(folder(), { key: 'Enter' })
    fireEvent.keyDown(screen.getByTestId('media-scroll'), { key: 'Backspace' })
    expect(names()).toHaveLength(3)
    fireEvent.drop(folder(), { dataTransfer: bag('s') })
    expect(ops).toHaveBeenLastCalledWith([{ op: 'editBins', put: [{ asset: 's', bin: 'x' }] }])
  })

  it('the arrows go across and down; a missing file says so and is found from its tile', () => {
    useLibrary.setState({ look: 'tiles' })
    render(<MediaPanel />)
    fireEvent.click(itemOf('b2.mp4'))
    fireEvent.keyDown(itemOf('b2.mp4'), { key: 'ArrowRight' })
    expect(chosen()).toEqual(['b10.mp4'])
    fireEvent.keyDown(itemOf('b10.mp4'), { key: 'ArrowDown' })
    expect(chosen()).toEqual(['z.mp4'])
    expect(itemOf('z.mp4').textContent).toContain('File missing')
    fireEvent.click(within(itemOf('z.mp4')).getByRole('button', { name: 'Find' }))
    expect(useLibrary.getState().relink).toMatchObject({ asset: 'g' })
  })

  it('a search looks through all folders, whichever is open', () => {
    useLibrary.setState({ look: 'tiles', inside: 'x' })
    open(ASSETS, bins)
    render(<MediaPanel />)
    fireEvent.change(screen.getByRole('searchbox'), { target: { value: 'b2' } })
    expect(names()).toEqual(['b2.mp4'])
    expect(screen.queryByRole('navigation', { name: 'Folder' })).toBeNull()
    fireEvent.change(screen.getByRole('searchbox'), { target: { value: '' } })
    expect(names()).toEqual(['b10.mp4'])
  })

  it('the list is a switch away, and stays chosen', () => {
    useLibrary.setState({ look: 'tiles' })
    render(<MediaPanel />)
    fireEvent.click(screen.getByRole('button', { name: 'Show as a list' }))
    expect(localStorage.getItem('ovs.media.list')).toBe('added asc list')
    expect(itemOf('b2.mp4').className).toContain('media-item')
    fireEvent.click(screen.getByRole('button', { name: 'Show as tiles' }))
    expect(itemOf('b2.mp4').className).toContain('media-tile')
  })

  it('as many beside each other as fit, and only those in sight', () => {
    const many = tilesOf(Array.from({ length: 1000 }, (_, i) => asset(`a${i}`, `${i}.mp4`)), [], { ...by, inside: null }, false)
    const narrow = placed(many, 'tiles', 276)
    expect(narrow.cols).toBe(2)
    expect(narrow.boxes[1]).toMatchObject({ top: 0, left: 142, width: 134 })
    expect(narrow.boxes[2]!.top).toBe(narrow.boxes[3]!.top)
    expect(placed(many, 'tiles', 100).cols).toBe(1)
    expect(placed(many, 'tiles', 540).cols).toBe(4)
    const { first, last } = inSight(narrow.boxes, narrow.total / 2, 600)
    expect(last - first).toBeLessThan(40)
    expect(narrow.boxes.at(-1)!.top + narrow.boxes.at(-1)!.height).toBe(narrow.total)
  })
})

describe('a video under the pointer', () => {
  it('plays in its tile, but not for someone who asked for less motion', async () => {
    vi.useFakeTimers()
    try {
      for (const less of [false, true]) {
        vi.stubGlobal('matchMedia', (q: string) => ({ matches: less && q.includes('reduce'), media: q, addEventListener() {}, removeEventListener() {} }))
        vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ mediaToken: 't' }), { status: 200 }))
        const { container } = render(<HoverVideo asset={asset('v', 'v.mp4')} />)
        await act(async () => void (await vi.advanceTimersByTimeAsync(500)))
        expect(container.querySelector('video') !== null).toBe(!less)
        cleanup()
      }
    } finally {
      vi.useRealTimers()
    }
  })
})

describe('hundreds of files', () => {
  it('only the lines in sight are drawn', () => {
    const many = Array.from({ length: 600 }, (_, i) => asset(`a${i}`, `clip ${i}.mp4`))
    open(many)
    render(<MediaPanel />)
    expect(screen.getAllByTestId('media-item').length).toBeLessThan(40)
    expect((screen.getByRole('listbox') as HTMLElement).style.height).toBe(`${600 * 48}px`)
    const rows = rowsOf(many, [], { sort: 'added', desc: false, shut: [] }, false)
    const mid = inSight(placed(rows, 'list', 276).boxes, 300 * 48, 480)
    expect([mid.first, mid.last]).toEqual([294, 315])
    const box = screen.getByTestId('media-scroll')
    box.scrollTop = 300 * 48
    fireEvent.scroll(box)
    expect(names()).toContain('clip 305.mp4')
    expect(names()).not.toContain('clip 20.mp4')
  })
})
