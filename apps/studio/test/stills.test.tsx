// @vitest-environment jsdom
// Save frame and Freeze frame in the studio: which clip is meant, what the core is asked, and what shows after.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createProject, type Item } from '@ovs/project'
import { describeEdit } from '../src/panels/HistoryPanel'
import { ko } from '../src/i18n/ko'
import { useStudio } from '../src/store'
import { command, shortcutOf } from '../src/timeline/commands'
import { clipToHold, freezeFrame, saveFrame } from '../src/timeline/stills'

const first = useStudio.getState()
let posts: { url: string; body: Record<string, unknown> }[] = []
let seq = ''
let answer: () => Response

const clip = (id: string, start: number, len: number, asset = 'v'): Item =>
  ({ id, type: 'clip', asset, start, in: 0, out: len, version: 3, volumeDb: 0, transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 } }) as Item
const track = (id: string, items: Item[], more = {}) => ({ id, kind: 'video', name: id, muted: false, items, ...more })
const asset = (id: string, kind: string) => ({ id, path: `media/${id}`, kind, durationFrames: 300, hasAudio: false, vfr: false, proxy: null, meta: {} })

function open(tracks: unknown[], more = {}) {
  const p = createProject('Film')
  seq = p.sequence.id
  const project = { ...p.project, assets: { v: asset('v', 'video'), p: asset('p', 'image') } }
  useStudio.setState({ ...first, lang: 'en', dir: 'C:\\v', tab: 'captions', project, sequences: new Map([[seq, { ...p.sequence, tracks }]]), currentSequence: seq, playhead: 20, ...more } as never)
}
const held = () => clipToHold(useStudio.getState())?.id

beforeEach(() => {
  posts = []
  answer = () => new Response(JSON.stringify({ asset: 'a9', name: 'Film 0m00s20.png', item: 'i9', right: 'i8' }), { status: 200 })
  vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
    posts.push({ url: String(url), body: JSON.parse(String(init?.body)) })
    return answer()
  })
})
afterEach(() => {
  vi.unstubAllGlobals()
  useStudio.setState(first, true)
})

describe('Freeze frame', () => {
  it('means the clip in front, or the chosen one', () => {
    open([track('v1', [clip('a', 0, 60)]), track('v2', [clip('b', 10, 60)]), track('v3', [clip('pic', 0, 60, 'p')])])
    expect(held()).toBe('b')
    useStudio.setState({ selection: ['a'] })
    expect(held()).toBe('a')
    useStudio.setState({ selection: ['pic'] })
    expect(held()).toBeUndefined()
    expect(command('freezeFrame').enabled(useStudio.getState())).toBe(false)
  })

  it('leaves hidden and locked tracks alone, and needs a clip at the playhead', () => {
    open([track('v1', [clip('a', 0, 60)]), track('v2', [clip('b', 0, 60)], { muted: true }), track('v3', [clip('c', 0, 60)], { locked: true })])
    expect(held()).toBe('a')
    useStudio.setState({ playhead: 60 })
    expect(held()).toBeUndefined()
  })

  it('asks the core once, and chooses the held picture', async () => {
    open([track('v1', [clip('a', 0, 60)])])
    await Promise.all([freezeFrame(), freezeFrame()])
    expect(posts).toEqual([{ url: '/api/frames/hold', body: { sequence: seq, item: 'a', expect: 3, at: 20, actor: { kind: 'human', name: 'user' } } }])
    expect(useStudio.getState().selection).toEqual(['i9'])
    expect(describeEdit('Freeze frame', ko)).toBe('화면 정지')
  })

  it('says why not, and can be tried again', async () => {
    open([track('v1', [clip('a', 0, 60)])])
    answer = () => new Response(JSON.stringify({ error: { code: 'NothingToHold', message: 'x' } }), { status: 400 })
    await freezeFrame()
    expect(useStudio.getState().toast).toBe('Only a video clip at the playhead can stand still.')
    await freezeFrame()
    expect(posts.length).toBe(2)
  })
})

describe('Save frame', () => {
  it('puts the frame in Media and shows it there', async () => {
    open([track('v1', [clip('a', 0, 60)])])
    await saveFrame()
    expect(posts).toMatchObject([{ url: '/api/frames/save', body: { sequence: seq, at: 20 } }])
    expect(useStudio.getState().tab).toBe('media')
    expect(useStudio.getState().toast).toContain('Film 0m00s20.png')
  })

  it('both have a key', () => {
    expect([shortcutOf('freezeFrame'), shortcutOf('saveFrame')]).toEqual(['Alt+F', 'Alt+S'])
  })
})
