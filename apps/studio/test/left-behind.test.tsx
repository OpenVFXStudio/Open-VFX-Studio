// What must not be left over when the timeline, the project or what the viewer shows changes under a feature that runs:
// playback, a tool that waits for a press on the picture, a part being listened to, files on their way in.
// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createProject } from '@ovs/project'
import { setTool, useCut } from '../src/cut/state'
import { importDropped } from '../src/dropFiles'
import { useLibrary } from '../src/mediaLibrary'
import { Preview, resetSpeedMedia } from '../src/preview/Preview'
import { endPart, playPart } from '../src/preview/part'
import { showSource } from '../src/source/act'
import { clearShown, useSource } from '../src/source/shown'
import { useStudio } from '../src/store'
import { useFollow } from '../src/track/follow'
import { useReframe } from '../src/track/reframe'
import { CutDialog } from '../src/words/CutDialog'
import { useMediaFind } from '../src/workspace/find'
import { freezeFrame } from '../src/timeline/stills'
import { useCommandKeys } from '../src/timeline/commands'
import { useViewer } from '../src/preview/viewer'
import { CaptionInspector } from '../src/words/CaptionInspector'
import { forgetWords } from '../src/words/waiting'
import { clean, clip, core, item, openProject, posts, track } from './pressed'

/** With a token the viewer draws the layers. */
const media = vi.hoisted(() => ({ token: undefined as string | undefined }))
vi.mock('../src/api', async (real) => ({ ...(await real<typeof import('../src/api')>()), getMediaToken: async () => media.token }))

let frames = new Map<number, FrameRequestCallback>()
let now = 0
const tick = (ms: number) =>
  act(() => {
    now += ms
    const due = frames
    frames = new Map()
    for (const f of due.values()) f(now)
  })
const studio = () => useStudio.getState()

beforeEach(async () => {
  clean()
  await openProject([track('V1', 'video', [clip('p', 0), clip('q', 100)])])
  const other = { ...createProject('U').sequence, id: 's2', name: 'Other', tracks: [track('W1', 'video', [clip('r', 0), clip('u', 100)])] }
  useStudio.setState((s) => ({ sequences: new Map([...s.sequences, ['s2', other]]), project: { ...s.project!, sequenceIds: ['s', 's2'] } }))
  frames = new Map()
  now = 1000
  let asked = 0
  vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => {
    frames.set(++asked, cb)
    return asked
  })
  vi.stubGlobal('cancelAnimationFrame', (id: number) => void frames.delete(id))
  vi.spyOn(performance, 'now').mockImplementation(() => now)
  HTMLMediaElement.prototype.play = async () => undefined
  HTMLMediaElement.prototype.pause = () => undefined
  resetSpeedMedia()
})
afterEach(() => {
  cleanup()
  act(() => {
    clearShown()
    endPart()
    forgetWords()
    media.token = undefined
    useViewer.setState({ full: false })
    setTool(null)
    useStudio.setState({ vfxPick: null, agentWork: { editing: [], stopped: null } as never })
    useFollow.setState({ pointing: null })
    useReframe.setState({ pointing: null })
  })
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('playback', () => {
  const playing = () => screen.getByTestId('btn-play').getAttribute('aria-label') !== 'Play'

  it('ends with the timeline it was on: the other one stands still', () => {
    render(<Preview />)
    fireEvent.click(screen.getByTestId('btn-play'))
    tick(1000)
    expect(playing()).toBe(true)
    act(() => studio().setCurrentSequence('s2'))
    const at = studio().playhead
    tick(1000)
    expect(studio().playhead).toBe(at)
    expect(playing()).toBe(false)
    expect(studio().playing).toBe(false)
  })

  it('ends with the project it was in', () => {
    render(<Preview />)
    fireEvent.click(screen.getByTestId('btn-play'))
    tick(1000)
    act(() => useStudio.setState((s) => ({ project: { ...s.project!, id: 'another' } })))
    tick(1000)
    expect(playing()).toBe(false)
  })

  it('of a part from a list brings the timeline back into the viewer, also when the playhead is there already', () => {
    render(<Preview />)
    act(() => studio().setPlayhead(10))
    act(() => void showSource('a'))
    expect(useSource.getState().asset).toBe('a')
    act(() => playPart({ id: 'x', from: 10, to: 60 }))
    expect(useSource.getState().asset).toBeNull()
    tick(500)
    tick(500)
    expect(studio().playhead).toBeGreaterThan(10)
  })
})

describe('a tool that waits for a press on the picture', () => {
  it('brings the timeline back into the viewer when a file is there', () => {
    act(() => void showSource('a'))
    act(() => useFollow.setState({ pointing: { target: { item: 'p' }, method: 'area' } }))
    expect(useSource.getState().asset).toBeNull()
    act(() => useFollow.setState({ pointing: null }))
    act(() => void showSource('a'))
    act(() => useReframe.setState({ pointing: { item: 'p', method: 'area' } }))
    expect(useSource.getState().asset).toBeNull()
  })

  it('is put away when a file is shown, so no press goes to a picture out of sight', () => {
    act(() => {
      useFollow.setState({ pointing: { target: { item: 'p' }, method: 'area' } })
      useReframe.setState({ pointing: { item: 'p', method: 'area' } })
    })
    act(() => void showSource('a'))
    expect(useSource.getState().asset).toBe('a')
    expect([useFollow.getState().pointing, useReframe.getState().pointing]).toEqual([null, null])
  })
})

describe('one tool on the picture', () => {
  it('the one taken up last puts the others down', () => {
    act(() => setTool({ kind: 'pick', item: 'p' }))
    act(() => useFollow.setState({ pointing: { target: { item: 'p' }, method: 'area' } }))
    expect(useCut.getState().tool).toBeNull()
    act(() => useReframe.setState({ pointing: { item: 'p', method: 'area' } }))
    expect(useFollow.getState().pointing).toBeNull()
    act(() => setTool({ kind: 'draw', item: 'p', shape: 'pen' }))
    expect(useReframe.getState().pointing).toBeNull()
    act(() => useStudio.setState({ vfxPick: { item: 'p', session: null, mask: null, atSec: 0, attempt: 1, queued: null } as never }))
    expect(useCut.getState().tool).toBeNull()
    act(() => setTool({ kind: 'pick', item: 'p' }))
    expect([studio().vfxPick, useCut.getState().tool?.kind]).toEqual([null, 'pick'])
    act(() => setTool(null))
  })
})

describe('another project', () => {
  it('opens on all of its media, also when the list was out of sight', () => {
    useLibrary.setState({ show: 'missing', chosen: ['a'], inside: 'b1' })
    useMediaFind.setState({ text: 'sea', kind: 'audio' })
    act(() => useStudio.setState({ dir: '/q' }))
    expect(useLibrary.getState()).toMatchObject({ show: 'all', chosen: [], inside: null })
    expect(useMediaFind.getState()).toMatchObject({ text: '', kind: 'all' })
  })
})

describe('the question before a cut', () => {
  it('goes away with the timeline whose times it holds', () => {
    const onClose = vi.fn()
    render(<CutDialog cut={{ ranges: [{ start: 10, end: 20 }], list: [], through: ['V1'], breath: 0.3, onCut: () => undefined }} onClose={onClose} />)
    expect(onClose).not.toHaveBeenCalled()
    act(() => studio().setCurrentSequence('s2'))
    expect(onClose).toHaveBeenCalledOnce()
  })
})

describe('files on their way in', () => {
  it('go on the timeline they were dropped on, not on the one opened meanwhile', async () => {
    let answer = () => {}
    core.wait = (url) => (url === '/api/import' ? new Promise<void>((r) => (answer = r)) : Promise.resolve())
    const plain = globalThis.fetch
    vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
      const r = await plain(url, init)
      return String(url) === '/api/import' ? new Response(JSON.stringify({ assets: [studio().project!.assets.a] })) : r
    })
    const done = importDropped(['C:/clips/take.mp4'], { at: 300 })
    await waitFor(() => expect(answer.toString()).not.toBe('() => {}'))
    act(() => studio().setCurrentSequence('s2'))
    answer()
    await done
    const added = posts.filter((p) => p.url === '/api/ops').flatMap((p) => p.body.ops)
    expect(added.map((o) => [o.op, 'sequence' in o ? o.sequence : null])).toEqual([['addItem', 's']])
  })
})

describe('Freeze frame', () => {
  it('comes after the edit of a key that is still held down: the core knows the clip only then', async () => {
    act(() => studio().holdLocal('volume', () => [{ op: 'setItem', sequence: 's', item: 'p', patch: { volumeDb: -6 } } as never]))
    await freezeFrame()
    expect(posts.map((p) => p.url).filter((u) => /ops|frames/.test(u))).toEqual(['/api/ops', '/api/frames/hold'])
  })

  it('chooses nothing on a timeline opened meanwhile', async () => {
    let answer = () => {}
    const asked = new Promise<void>((there) => {
      core.wait = (url) => (url === '/api/frames/hold' ? new Promise<void>((r) => ((answer = r), there())) : Promise.resolve())
    })
    const done = freezeFrame()
    await asked
    act(() => {
      studio().setCurrentSequence('s2')
      studio().setSelection(['r'])
    })
    answer()
    await done
    expect(studio().selection).toEqual(['r'])
  })
})

describe('words being typed', () => {
  const line = { id: 'k', type: 'caption', start: 0, duration: 60, version: 1, text: 'One', style: 'default' }
  const other = () => ({ ...createProject('U').sequence, id: 's2', name: 'Other', tracks: [track('W1', 'video', [])] })
  const begin = async (chosen: string[] = []) => {
    await openProject([track('V1', 'video', [clip('p', 0)]), track('C1', 'caption', [line as never])], chosen)
    useStudio.setState((s) => ({ sequences: new Map([...s.sequences, ['s2', other()]]), project: { ...s.project!, sequenceIds: ['s', 's2'] } }))
  }
  const typeOnPicture = async (words: string) => {
    media.token = 'mt'
    render(<Preview />)
    await waitFor(() => expect(document.querySelector('[data-caption="k"]')).toBeTruthy())
    fireEvent.dblClick(screen.getByTestId('preview-stage'), { clientX: 0, clientY: 0 })
    await waitFor(() => expect(document.querySelector('.words-on-picture textarea')).toBeTruthy())
    fireEvent.change(document.querySelector('.words-on-picture textarea')!, { target: { value: words } })
  }
  const opens = (sequence: string) => act(() => studio().handleEvent({ type: 'timeline', sequence }))
  const busy = (on: boolean) => act(async () => useStudio.setState({ agentWork: { editing: on ? [{ name: 'a' }] : [], stopped: null } as never }))
  /** What the line says on its own timeline. */
  const written = () => item('k').text

  it('on the picture are kept on their timeline when an agent or another window opens another', async () => {
    await begin()
    await typeOnPicture('Two')
    opens('s2')
    expect(document.querySelector('.words-on-picture')).toBeNull()
    expect(written()).toBe('Two')
  })

  it('wait for the agent that opened it, then go where they were typed', async () => {
    await begin()
    await typeOnPicture('Two')
    await busy(true)
    opens('s2')
    expect(written()).toBe('One')
    await busy(false)
    expect(written()).toBe('Two')
  })

  it('never go into a copy of the project, whose lines have the same ids; they come with their own', async () => {
    await begin()
    await typeOnPicture('Two')
    const mine = studio().dir
    await act(async () => useStudio.setState({ dir: '/copy' }))
    expect(document.querySelector('.words-on-picture')).toBeNull()
    expect(written()).toBe('One')
    await act(async () => useStudio.setState({ dir: mine }))
    expect(written()).toBe('Two')
  })

  it('in the inspector are kept in the same way; given up with Escape they are not', async () => {
    await begin(['k'])
    render(<CaptionInspector />)
    const field = () => screen.getByRole('textbox', { name: 'Caption text' })
    fireEvent.change(field(), { target: { value: 'No' } })
    fireEvent.keyDown(field(), { key: 'Escape' })
    opens('s2')
    expect(written()).toBe('One')
    opens('s')
    act(() => studio().setSelection(['k']))
    fireEvent.change(field(), { target: { value: 'Three' } })
    opens('s2')
    expect(written()).toBe('Three')
  })
})

describe('Select', () => {
  it('tells the core to stop when the timeline is left, once, so that the card is free', async () => {
    const stops = () => posts.filter((p) => p.url === '/api/vfx/pick/stop').map((p) => (p.body as { session?: string }).session)
    act(() => useStudio.setState({ vfxPick: { item: 'p', session: 'e1', mask: null, atSec: 0, attempt: 1, queued: null } as never }))
    act(() => studio().setCurrentSequence('s2'))
    expect(studio().vfxPick).toBeNull()
    await waitFor(() => expect(stops()).toEqual(['e1']))
  })
})

describe('Escape', () => {
  const escape = (el: Element | Window = window) => act(() => void fireEvent.keyDown(el, { key: 'Escape' }))
  const tool = () => useCut.getState().tool?.kind
  beforeEach(() => act(() => studio().setSelection(['p'])))

  it.each(['tool first', 'full screen first'])('leaves full screen, then the tool (%s)', (order) => {
    render(<Preview />)
    const both = [() => setTool({ kind: 'pick', item: 'p' }), () => useViewer.setState({ full: true })]
    for (const f of order === 'tool first' ? both : both.reverse()) act(f)
    escape()
    expect([useViewer.getState().full, tool()]).toEqual([false, 'pick'])
    escape()
    expect(tool()).toBeUndefined()
    expect(studio().selection).toEqual(['p'])
  })

  it('leaves full screen, then Select', () => {
    render(<Preview />)
    act(() => useStudio.setState({ vfxPick: { item: 'p', session: 'e2', mask: null, atSec: 0, attempt: 1, queued: null } as never }))
    act(() => useViewer.setState({ full: true }))
    escape()
    expect([useViewer.getState().full, studio().vfxPick?.session]).toEqual([false, 'e2'])
    escape()
    expect(studio().vfxPick).toBeNull()
  })

  it('in a dialog is only the dialog’s', () => {
    render(<><Preview /><div role="dialog" aria-modal="true"><button>In it</button></div></>)
    act(() => setTool({ kind: 'pick', item: 'p' }))
    escape(screen.getByText('In it'))
    expect(tool()).toBe('pick')
  })
})

describe('Delete in the viewer', () => {
  function Window() {
    useCommandKeys()
    return <Preview />
  }
  it('takes no clip off the timeline while a file is shown', () => {
    render(<Window />)
    act(() => studio().setSelection(['p']))
    act(() => void showSource('a'))
    for (const shiftKey of [false, true]) fireEvent.keyDown(screen.getByTestId('preview'), { key: 'Delete', shiftKey })
    expect(item('p')).toBeTruthy()
    act(() => clearShown())
    fireEvent.keyDown(screen.getByTestId('preview'), { key: 'Delete' })
    expect(item('p')).toBeUndefined()
  })
})
