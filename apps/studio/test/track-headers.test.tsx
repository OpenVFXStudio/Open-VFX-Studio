// Spec 2026-12-22, stage 1: the timeline's track headers (names, switches, menu, groups, heights) and the ops behind them.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { applyOps, createProject, type Op, type Sequence, type Track } from '@ovs/project'
import { Layout } from '../src/panels/Layout'
import { lightInkOn } from '../src/timeline/draw'
import { Timeline } from '../src/timeline/Timeline'
import { addTrackOps, freeGroupName, groupWithOps, moveTrackOps, newTrackName, TRACK_COLORS } from '../src/timeline/trackEdits'
import { firstScroll } from '../src/timeline/useTimelineView'
import { buildRows, rowsHeight, trackTag } from '../src/timeline/rows'
import { refused } from './publicOps'
import { ConfirmDialog } from '../src/ui/ConfirmDialog'
import { useStudio } from '../src/store'

const TR = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
const clip = (id: string, start: number) => ({ id, type: 'clip' as const, start, version: 1, asset: 'a', in: 0, out: 50, volumeDb: 0, transform: TR })
const T = (id: string, kind: Track['kind'], o: Partial<Track> = {}): Track => ({ id, kind, name: id, muted: false, items: [], ...o })

/** The video tracks from the top of the screen down, with `ops` done on `tracks`. */
function shown(tracks: Track[], ops: Op[], kind: Track['kind'] = 'video'): string[] {
  const p = createProject('T')
  const seq: Sequence = { ...p.sequence, tracks }
  const doc = { project: p.project, sequences: new Map([[seq.id, seq]]) }
  const after = applyOps(doc, ops.map((o) => ({ ...o, sequence: seq.id }) as Op), { kind: 'human', name: 'user' }, new Map())
  if (!after.ok) throw new Error(after.error.message)
  const now = after.state.sequences.get(seq.id)!.tracks
  const ids = now.filter((t) => t.kind === kind).map((t) => t.id)
  return kind === 'video' ? ids.reverse() : ids
}

describe('track edits', () => {
  // On screen: d, c, b, a.
  const video = ['a', 'b', 'c', 'd'].map((id) => T(id, 'video'))
  it('Move up and Move down go one place on the screen, where video is stacked back to front', () => {
    expect(shown(video, moveTrackOps('s', video, 0, -1))).toEqual(['d', 'c', 'a', 'b'])
    expect(shown(video, moveTrackOps('s', video, 3, 1))).toEqual(['c', 'd', 'b', 'a'])
    expect(moveTrackOps('s', video, 0, 1)).toEqual([])
    expect(moveTrackOps('s', video, 3, -1)).toEqual([])
    const sound = ['x', 'y'].map((id) => T(id, 'audio'))
    expect(shown([...video, ...sound], moveTrackOps('s', [...video, ...sound], 5, -1), 'audio')).toEqual(['y', 'x'])
  })
  it('a move passes a whole group, and stays inside its own', () => {
    // On screen: d, [c, b], a.
    const g = video.map((t) => (t.id === 'b' || t.id === 'c' ? { ...t, group: 'G' } : t))
    const rows = (tracks: Track[], ops: Op[]) => {
      const p = shown(tracks, ops).map((id) => tracks.find((t) => t.id === id)!)
      return buildRows([...p].reverse(), { open: new Set(), size: 'm' }).map((r) => (r.kind === 'group' ? 'G' : r.kind === 'track' ? [...p].reverse()[r.track]!.id : '-'))
    }
    expect(rows(g, moveTrackOps('s', g, 3, 1))).toEqual(['G', 'd', 'a'])
    expect(rows(g, moveTrackOps('s', g, 0, -1))).toEqual(['d', 'a', 'G'])
    expect(moveTrackOps('s', g, 2, -1)).toEqual([])
    expect(shown(g, moveTrackOps('s', g, 2, 1))).toEqual(['d', 'b', 'c', 'a'])
  })
  it('groups with the track beside it, or joins the group there', () => {
    expect(groupWithOps('s', video, 1, -1, 'Group 1')).toEqual(['b', 'c'].map((track) => ({ op: 'setTrack', sequence: 's', track, patch: { group: 'Group 1' } })))
    const g = video.map((t) => (t.id === 'c' ? { ...t, group: 'G' } : t))
    expect(groupWithOps('s', g, 1, -1, 'Group 1')).toEqual([{ op: 'setTrack', sequence: 's', track: 'b', patch: { group: 'G' } }])
    expect(freeGroupName(g, (n) => `Group ${n}`)).toBe('Group 1')
    expect(freeGroupName([{ ...g[0]!, group: 'Group 1' }], (n) => `Group ${n}`)).toBe('Group 2')
  })
  it('a new track goes next to the one asked on, in its group; else at the end of its kind; its name is not taken', () => {
    const tracks = [T('a', 'video', { name: 'V1' }), T('b', 'video', { name: 'V3', group: 'G' }), T('s', 'audio', { name: 'A1' })]
    expect(newTrackName(tracks, 'video')).toBe('V4')
    expect(newTrackName(tracks, 'caption')).toBe('CC')
    expect(addTrackOps('q', tracks, 'video', 0)).toMatchObject([{ op: 'addTrack', kind: 'video' }, { op: 'moveTrack', index: 1 }])
    expect(addTrackOps('q', tracks, 'video', 1)).toMatchObject([{ patch: { group: 'G' } }, { op: 'moveTrack', index: 2 }])
    expect(addTrackOps('q', tracks, 'video')).toMatchObject([{ op: 'addTrack' }, { op: 'moveTrack', index: 2 }])
    // The end of the file is where a new track comes anyway.
    expect(addTrackOps('q', tracks, 'audio', 0)).toMatchObject([{ op: 'addTrack', name: 'A2' }])
    expect(addTrackOps('q', tracks, 'caption', 0)).toMatchObject([{ op: 'addTrack', name: 'CC' }])
  })
  it('the colours offered all take light words', () => {
    for (const c of TRACK_COLORS) expect(lightInkOn(c.hex), c.id).toBe(true)
  })
  it('the rows open with the line between picture and sound in sight', () => {
    const tracks = [...Array.from({ length: 12 }, (_, i) => T(`v${i}`, 'video')), T('s1', 'audio'), T('s2', 'audio')]
    const rows = buildRows(tracks, { open: new Set(), size: 'm' })
    const at = firstScroll(rows, 300)
    const divider = rows.find((r) => r.kind === 'divider')!
    expect(divider.top - at).toBeGreaterThan(120)
    expect(divider.top - at).toBeLessThan(300)
    expect(at).toBeLessThanOrEqual(rowsHeight(rows) - 300)
    expect(firstScroll(rows, 5000)).toBe(0)
  })
})

describe('track headers', () => {
  const posts: Op[][] = []
  let seqId = ''
  let served: { project: unknown; sequence: unknown } = { project: null, sequence: null }
  const setTracks = async (tracks: Track[]) => {
    const p = createProject('T')
    seqId = p.sequence.id
    const seq = { ...p.sequence, tracks }
    served = { project: p.project, sequence: seq }
    await useStudio.getState().load()
    useStudio.setState({ selection: [], playhead: 0, lang: 'en', confirm: null, toast: null, agentWork: { editing: [], stopped: null } } as never)
  }
  beforeEach(() => {
    posts.length = 0
    localStorage.clear()
    HTMLCanvasElement.prototype.getContext = (() => null) as never
    vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
      const u = String(url)
      if (init?.method === 'POST' && u === '/api/ops') {
        const ops = JSON.parse(init.body ?? '{}').ops as Op[]
        const why = refused(ops)
        if (why) return new Response(JSON.stringify({ error: { code: 'Invalid', message: why } }), { status: 400 })
        posts.push(ops)
      }
      const body = u === '/api/project' ? { dir: '/p', project: served.project, rev: 0 } : u.startsWith('/api/sequence/') ? { ...(served.sequence as object), rev: 0 } : { rev: posts.length, touched: {}, entries: [], runs: [], jobs: [], comments: [], agents: [] }
      return new Response(JSON.stringify(body), { status: 200 })
    })
  })
  afterEach(() => {
    cleanup()
    vi.unstubAllGlobals()
  })
  const header = (name: string) => screen.getByRole('group', { name })
  const menuOf = (name: string) => {
    fireEvent.contextMenu(header(name), { clientX: 20, clientY: 60 })
    return screen.getByRole('menu')
  }
  const sent = async (n: number) => {
    await waitFor(() => expect(posts).toHaveLength(n))
    return posts[n - 1]
  }

  it('the captions fold into one row, video stands front to back, then sound', async () => {
    await setTracks([T('v1', 'video'), T('v2', 'video'), T('a1', 'audio'), T('k1', 'caption'), T('k2', 'caption')])
    render(<Timeline />)
    const names = () => within(screen.getByRole('group', { name: 'Tracks' })).getAllByRole('group').map((g) => g.getAttribute('aria-label'))
    expect(names()).toEqual(['Group Captions: 2 tracks', 'Track V2: v2', 'Track V1: v1', 'Track A1: a1'])
    fireEvent.click(screen.getByRole('button', { name: 'Open group Captions' }))
    expect(names()).toEqual(['Group Captions: 2 tracks', `Track ${trackTag(useStudio.getState().sequences.get(seqId)!.tracks, 3)}: k1`, `Track ${trackTag(useStudio.getState().sequences.get(seqId)!.tracks, 4)}: k2`, 'Track V2: v2', 'Track V1: v1', 'Track A1: a1'])
    // Kept for this project.
    cleanup()
    render(<Timeline />)
    expect(screen.getByRole('button', { name: 'Close group Captions' })).toBeTruthy()
  })

  it('lock, solo and mute are switches; solo only on sound tracks', async () => {
    await setTracks([T('v1', 'video'), T('a1', 'audio', { solo: true })])
    render(<Timeline />)
    expect(within(header('Track V1: v1')).queryByRole('button', { name: /Hear only/ })).toBeNull()
    fireEvent.click(screen.getByRole('button', { name: 'Lock track v1' }))
    expect(await sent(1)).toEqual([{ op: 'setTrack', sequence: seqId, track: 'v1', patch: { locked: true } }])
    expect(screen.getByRole('button', { name: 'Unlock track v1' }).getAttribute('aria-pressed')).toBe('true')
    const solo = screen.getByRole('button', { name: 'Hear every track again (only a1 now)' })
    expect(solo.getAttribute('aria-pressed')).toBe('true')
    fireEvent.click(solo)
    expect(await sent(2)).toEqual([{ op: 'setTrack', sequence: seqId, track: 'a1', patch: { solo: false } }])
  })

  it('a double click or F2 renames: Enter keeps the new name, Escape and an empty one do not', async () => {
    await setTracks([T('v1', 'video', { name: 'Main' })])
    render(<Timeline />)
    fireEvent.doubleClick(screen.getByText('Main'))
    let field = screen.getByRole('textbox', { name: 'Track name' }) as HTMLInputElement
    expect(document.activeElement).toBe(field)
    field.value = 'Other'
    fireEvent.keyDown(field, { key: 'Escape' })
    expect(screen.queryByRole('textbox')).toBeNull()
    fireEvent.keyDown(header('Track V1: Main'), { key: 'F2' })
    field = screen.getByRole('textbox', { name: 'Track name' }) as HTMLInputElement
    field.value = '  '
    fireEvent.keyDown(field, { key: 'Enter' })
    expect(posts).toEqual([])
    fireEvent.keyDown(header('Track V1: Main'), { key: 'F2' })
    field = screen.getByRole('textbox', { name: 'Track name' }) as HTMLInputElement
    field.value = 'Interview'
    // Typing in the field is not a key for the timeline.
    fireEvent.keyDown(field, { key: 'Delete' })
    fireEvent.keyDown(field, { key: 'Enter' })
    expect(await sent(1)).toEqual([{ op: 'setTrack', sequence: seqId, track: 'v1', patch: { name: 'Interview' } }])
    expect(document.activeElement).toBe(header('Track V1: Interview'))
  })

  it('a name typed is kept when its header goes (scrolled out of sight), once', async () => {
    await setTracks([T('v1', 'video', { name: 'Main' })])
    const { unmount } = render(<Timeline />)
    fireEvent.doubleClick(screen.getByText('Main'))
    ;(screen.getByRole('textbox', { name: 'Track name' }) as HTMLInputElement).value = 'Interview'
    unmount()
    expect(await sent(1)).toEqual([{ op: 'setTrack', sequence: seqId, track: 'v1', patch: { name: 'Interview' } }])
    expect(posts).toHaveLength(1)
  })

  it('a name typed while an agent starts to work is not dropped without a word; one left alone takes nothing back', async () => {
    await setTracks([T('v1', 'video', { name: 'Main' })])
    render(<Timeline />)
    const open = () => (fireEvent.keyDown(screen.getByRole('group', { name: /^Track V1/ }), { key: 'F2' }), screen.getByRole('textbox', { name: 'Track name' }) as HTMLInputElement)
    let field = open()
    // Renamed by an agent while the field is open.
    act(() => {
      const s = useStudio.getState()
      const seq = s.sequences.get(seqId)!
      useStudio.setState({ sequences: new Map([[seqId, { ...seq, tracks: [{ ...seq.tracks[0]!, name: 'Agent name' }] }]]) })
    })
    fireEvent.keyDown(field, { key: 'Enter' })
    expect(posts).toEqual([])
    field = open()
    field.value = 'Interview'
    act(() => useStudio.setState({ agentWork: { editing: [{ actor: 'x', runId: 'r', description: '', sinceSec: 0 }], stopped: null } }))
    fireEvent.keyDown(field, { key: 'Enter' })
    expect(posts).toEqual([])
    expect(useStudio.getState().toast).toBe('Your edit was not applied. The agent is working. Wait until it is done or stop it, then try again.')
  })

  it('dragging the lower edge sets the height, one edit at the end; a double click gives it back', async () => {
    await setTracks([T('v1', 'video')])
    render(<Timeline />)
    const edge = header('Track V1: v1').querySelector('.track-edge')!
    const pointer = (type: string, clientY: number) => act(() => void edge.dispatchEvent(new MouseEvent(type, { bubbles: true, button: 0, clientY })))
    pointer('pointerdown', 100)
    pointer('pointermove', 120)
    pointer('pointermove', 130)
    expect(header('Track V1: v1').style.height).toBe('90px')
    expect(posts).toEqual([])
    pointer('pointerup', 130)
    expect(await sent(1)).toEqual([{ op: 'setTrack', sequence: seqId, track: 'v1', patch: { height: 90 } }])
    fireEvent.doubleClick(edge)
    expect(await sent(2)).toEqual([{ op: 'setTrack', sequence: seqId, track: 'v1', patch: { height: null } }])
    // Escape gives the drag up.
    pointer('pointerdown', 100)
    pointer('pointermove', 150)
    fireEvent.keyDown(window, { key: 'Escape' })
    pointer('pointerup', 150)
    await new Promise((r) => setTimeout(r, 20))
    expect(posts).toHaveLength(2)
    expect(header('Track V1: v1').style.height).toBe('60px')
  })

  it('Follow cuts is in the menu; the header shows it only while it is off, where one click turns it on again', async () => {
    await setTracks([T('v1', 'video')])
    render(<Timeline />)
    const switches = () => within(header('Track V1: v1')).getAllByRole('button').map((b) => b.getAttribute('aria-label'))
    expect(switches()).toEqual(['Hide track v1', 'Lock track v1'])
    const item = () => within(menuOf('Track V1: v1')).getByRole('menuitemcheckbox', { name: 'Follow cuts' })
    expect(item().getAttribute('aria-checked')).toBe('true')
    fireEvent.click(item())
    expect(await sent(1)).toEqual([{ op: 'setTrack', sequence: seqId, track: 'v1', patch: { ripple: false } }])
    expect(switches()).toEqual(['Track v1 does not follow cuts: let it follow again', 'Hide track v1', 'Lock track v1'])
    fireEvent.click(screen.getByRole('button', { name: /does not follow cuts/ }))
    expect(await sent(2)).toEqual([{ op: 'setTrack', sequence: seqId, track: 'v1', patch: { ripple: true } }])
    expect(switches()).toEqual(['Hide track v1', 'Lock track v1'])
  })

  it('a group’s menu has Follow cuts for all of it, and folded it shows that a track inside does not', async () => {
    await setTracks([T('v1', 'video', { group: 'G' }), T('v2', 'video', { group: 'G', ripple: false })])
    render(<Timeline />)
    const group = () => screen.getByRole('group', { name: 'Group G: 2 tracks' })
    const item = () => within(menuOf('Group G: 2 tracks')).getByRole('menuitemcheckbox', { name: 'Follow cuts' })
    fireEvent.click(within(group()).getByRole('button', { name: 'Not every track in G follows cuts: let them all follow again' }))
    expect(await sent(1)).toEqual([{ op: 'setTrack', sequence: seqId, track: 'v2', patch: { ripple: true } }])
    expect(within(group()).queryByRole('button', { name: /follows cuts/ })).toBeNull()
    expect(item().getAttribute('aria-checked')).toBe('true')
    fireEvent.click(item())
    expect((await sent(2))!.map((o) => (o as { patch: object }).patch)).toEqual([{ ripple: false }, { ripple: false }])
    // Open, its tracks say it themselves.
    fireEvent.click(within(group()).getByRole('button', { name: 'Open group G' }))
    expect(within(group()).queryByRole('button', { name: /follows cuts/ })).toBeNull()
    expect(screen.getAllByRole('button', { name: /does not follow cuts/ })).toHaveLength(2)
  })

  it('the menu adds, colours and groups tracks; a new group stays open', async () => {
    await setTracks([T('v1', 'video'), T('v2', 'video')])
    render(<Timeline />)
    fireEvent.click(within(menuOf('Track V1: v1')).getByRole('menuitem', { name: 'Colour…' }))
    fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Teal' }))
    expect(await sent(1)).toEqual([{ op: 'setTrack', sequence: seqId, track: 'v1', patch: { color: TRACK_COLORS[1].hex } }])
    fireEvent.click(within(menuOf('Track V1: v1')).getByRole('menuitem', { name: 'Group with the one above' }))
    expect(await sent(2)).toHaveLength(2)
    expect(screen.getByRole('button', { name: 'Close group Group 1' })).toBeTruthy()
    fireEvent.click(within(menuOf('Group Group 1: 2 tracks')).getByRole('menuitem', { name: 'Hide all' }))
    expect(await sent(3)).toHaveLength(2)
    fireEvent.click(within(menuOf('Group Group 1: 2 tracks')).getByRole('menuitem', { name: 'Ungroup' }))
    expect((await sent(4))!.map((o) => (o as { patch: object }).patch)).toEqual([{ group: null }, { group: null }])
    fireEvent.click(within(menuOf('Track V1: v1')).getByRole('menuitem', { name: 'Add audio track' }))
    expect((await sent(5))![0]).toMatchObject({ op: 'addTrack', kind: 'audio', name: 'A1' })
  })

  it('deleting an empty track is at once; one with items asks first', async () => {
    await setTracks([T('v1', 'video', { items: [clip('c1', 0)] }), T('v2', 'video')])
    render(
      <>
        <Timeline />
        <ConfirmDialog />
      </>,
    )
    fireEvent.click(within(menuOf('Track V2: v2')).getByRole('menuitem', { name: 'Delete track' }))
    expect(await sent(1)).toEqual([{ op: 'removeTrack', sequence: seqId, track: 'v2', items: {} }])
    fireEvent.click(within(menuOf('Track V1: v1')).getByRole('menuitem', { name: 'Delete track…' }))
    const ask = await screen.findByText(/The item on it is deleted too/)
    expect(posts).toHaveLength(1)
    fireEvent.click(within(ask.closest('.dialog') as HTMLElement).getByRole('button', { name: 'Delete track' }))
    // With the clips it had when asked: one that came meanwhile (an agent's) is not deleted unseen.
    expect(await sent(2)).toEqual([{ op: 'removeTrack', sequence: seqId, track: 'v1', items: { c1: 1 } }])
  })

  it('Shift and the wheel over the headers change every row’s size, kept; the plain arrows go from header to header', async () => {
    await setTracks([T('v1', 'video'), T('v2', 'video')])
    render(<Timeline />)
    const column = screen.getByRole('group', { name: 'Tracks' })
    act(() => void column.dispatchEvent(new WheelEvent('wheel', { deltaY: -100, shiftKey: true, bubbles: true, cancelable: true })))
    expect(header('Track V1: v1').style.height).toBe('96px')
    cleanup()
    render(<Timeline />)
    expect(header('Track V1: v1').style.height).toBe('96px')
    header('Track V2: v2').focus()
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowDown' })
    expect(document.activeElement).toBe(header('Track V1: v1'))
  })

  it('only the rows in sight are mounted', async () => {
    await setTracks(Array.from({ length: 120 }, (_, i) => T(`v${i}`, 'video')))
    render(<Timeline />)
    expect(document.querySelectorAll('.track-header').length).toBeLessThan(12)
  })

  it('the timeline’s height is dragged or stepped from the gap above it; a double click gives the first size back; kept', async () => {
    await setTracks([T('v1', 'video')])
    render(<Layout />)
    const sep = screen.getByRole('separator', { name: 'Resize the timeline' })
    const grid = document.querySelector<HTMLElement>('main.grid')!
    expect(grid.style.getPropertyValue('--tl-share')).toBe('0.4')
    fireEvent.keyDown(sep, { key: 'ArrowUp' })
    expect(grid.style.getPropertyValue('--tl-share')).toBe('0.44')
    fireEvent.doubleClick(sep)
    expect(grid.style.getPropertyValue('--tl-share')).toBe('0.4')
    for (let i = 0; i < 20; i++) fireEvent.keyDown(sep, { key: 'ArrowDown' })
    // Never under 160 px (jsdom's window is 768 px tall).
    expect(Number(grid.style.getPropertyValue('--tl-share')) * window.innerHeight).toBeCloseTo(160, 0)
    const kept = grid.style.getPropertyValue('--tl-share')
    cleanup()
    render(<Layout />)
    expect(document.querySelector<HTMLElement>('main.grid')!.style.getPropertyValue('--tl-share')).toBe(kept)
  })
})
