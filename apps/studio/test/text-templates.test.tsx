// @vitest-environment jsdom
// Text templates: scenes that say which of their props are fields, the library of them, and the fields as controls in
// the inspector.
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import * as P from '@ovs/project'
import type { Op, SceneItem, Track } from '@ovs/project'
import { CAPTION_FONTS } from '@ovs/scene/caption'
import { textWords } from '../src/cardWords'
import { en } from '../src/i18n/en'
import { LANGUAGES, MESSAGES } from '../src/i18n/prefs'
import { HUMAN, useStudio } from '../src/store'
import { headerOf, type SceneCard } from '../src/words/fields'
import { useDraft, withDraft } from '../src/words/draft'
import { addText, addTextOps, forgetTemplates, oneAtATime, restFrame } from '../src/words/templates'
import { forgetHeaders, TextFields } from '../src/words/TextFields'
import { TextLibrary } from '../src/words/TextLibrary'
import { refused } from './publicOps'

const DIR = join(__dirname, '../../../playbooks/scenes')
const files = readdirSync(DIR).filter((f) => f.startsWith('text-'))
const source = (f: string) => readFileSync(join(DIR, f), 'utf8').replace(/\r\n/g, '\n')
const cards = files.map((f) => ({ name: f, ...headerOf(source(f))! }))

const first = useStudio.getState()
const scene = (id: string, start: number, duration: number, o: Partial<SceneItem> = {}): SceneItem => ({ id, type: 'scene', start, version: 1, duration, src: 'scenes/text-plain.html', props: { text: 'Hi', size: 100 }, transform: { ...P.DEFAULT_TRANSFORM }, ...o })
const track = (id: string, kind: Track['kind'], items: Track['items'], o: Partial<Track> = {}): Track => ({ id, kind, name: id, muted: false, items, ...o })
let edits: Op[][]
let posted: string[]

function open(tracks: Track[], state: Record<string, unknown> = {}) {
  const made = P.createProject('T')
  const seq = { ...made.sequence, tracks }
  edits = []
  posted = []
  useStudio.setState({
    ...first,
    project: made.project,
    sequences: new Map([[seq.id, seq]]),
    currentSequence: seq.id,
    applyLocal: async (ops: Op[]) => {
      expect(refused(ops)).toBeNull()
      const s = useStudio.getState()
      const done = P.applyOps({ project: s.project!, sequences: s.sequences }, ops, HUMAN, new Map())
      if (!done.ok) throw new Error(done.error.message)
      edits.push(ops)
      useStudio.setState({ sequences: done.state.sequences })
    },
    ...state,
  } as never)
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string }) => {
    if (init?.method === 'POST') posted.push(url)
    const json = (v: unknown) => new Response(JSON.stringify(v))
    if (url === '/api/session') return json({ mediaToken: 'm' })
    if (url === '/api/scene-examples') return json({ examples: [{ name: 'counter.html', title: 'Counter', props: {} }, ...cards] })
    const use = /scene-examples\/([^/]+)\/use/.exec(url)
    if (use) return json({ ...cards.find((c) => c.name === use[1]), src: `scenes/${use[1]}` })
    if (url.startsWith('/media/scenes/bare')) return new Response('<!doctype html><p>')
    if (url.startsWith('/media/scenes/')) return new Response(source(url.split('/')[3]!.split('?')[0]!))
    throw new Error(url)
  })
}
const now = () => useStudio.getState().sequences.get(useStudio.getState().currentSequence!)!
const props = () => (now().tracks[0]!.items[0] as SceneItem).props
beforeEach(() => {
  forgetTemplates()
  forgetHeaders()
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState(first, true)
  useDraft.setState({ on: null })
})

describe('the templates OVS ships', () => {
  it('fall back on the fonts the captions fall back on: the preview and the export are two browsers, and each takes a font of its own for `sans-serif`', () => {
    for (const f of files) expect(source(f), f).toContain(`font-family: var(--font), ${CAPTION_FONTS};`)
  })

  it('are a handful, each with its fields, in every language', () => {
    expect(files.length).toBeGreaterThanOrEqual(6)
    for (const c of cards) {
      expect(c.library, c.name).toBe('text')
      const names = c.fields!.map((f) => f.name)
      expect(new Set(names).size, c.name).toBe(names.length)
      // Every prop is a field and every field has a prop of its kind to start from.
      expect(Object.keys(c.props).sort(), c.name).toEqual([...names].sort())
      for (const f of c.fields!) {
        const v = c.props[f.name]
        expect(f.label, `${c.name} ${f.name}`).toBeTruthy()
        for (const { id } of LANGUAGES) {
          const { fields, texts } = MESSAGES[id].own as { fields: Record<string, string>; texts: Record<string, { fields: Record<string, string> }> }
          expect(textWords(c, c.name, id).label(f), `${c.name} ${f.name} ${id}`).toBe(texts[c.name.replace('.html', '')]!.fields[f.name] ?? fields[f.name])
        }
        if (f.kind === 'number') expect(typeof v === 'number' && v >= f.min && v <= f.max, `${c.name} ${f.name}`).toBe(true)
        else if (f.kind === 'color') expect(v).toMatch(/^#[0-9a-f]{6}$/)
        else expect(typeof v).toBe(f.kind === 'toggle' ? 'boolean' : 'string')
      }
      const texts = c.fields!.filter((f) => f.kind === 'text').map((f) => f.name)
      expect(Object.keys(en.own.texts[c.name.replace('.html', '') as keyof typeof en.own.texts].props), c.name).toEqual(texts)
      const html = source(c.name)
      // A prop left out is the same in the page as on the tile, and every text can be edited on the picture.
      expect(JSON.parse(/const defaults = (.*)/.exec(html)![1]!), c.name).toEqual(c.props)
      for (const t of texts) expect(html, `${c.name} ${t}`).toContain(`data-text="${t}"`)
    }
  })
})

describe('a scene header', () => {
  it('is read from the first line; anything else, and fields nobody knows, are left out', () => {
    expect(headerOf('<!doctype html>')).toBeNull()
    expect(headerOf('<!-- ovs-example: {oops} -->')).toBeNull()
    const c = headerOf('<!-- ovs-example: {"title":"T","props":{"a":1},"fields":[{"name":"a","label":"A","kind":"number","min":0,"max":2},{"name":"b","kind":"dial"},7]} -->\n<p>') as SceneCard
    expect(c.fields!.map((f) => f.name)).toEqual(['a'])
  })
})

describe('adding a text', () => {
  const at = { src: 'scenes/text-plain.html', props: { text: 'Hi' }, start: 30, duration: 60 }
  it('goes above every picture in that time, on a track that is free, or on a new one', () => {
    const seq = (tracks: Track[]) => ({ ...P.createProject('T').sequence, tracks })
    const busy = track('V1', 'video', [scene('a', 0, 100)])
    const made = addTextOps(seq([busy, track('V2', 'video', [])]), at, 'Text')
    expect(made.ops).toMatchObject([{ op: 'addItem', track: 'V2', item: { type: 'scene', src: at.src, start: 30, duration: 60 } }])
    const fresh = addTextOps(seq([busy, track('V2', 'video', [], { locked: true })]), at, 'Text').ops
    expect(fresh.map((o) => o.op)).toEqual(['addTrack', 'addItem'])
    // Dropped on a track: there, when it takes it.
    expect(addTextOps(seq([track('V1', 'video', []), track('V2', 'video', [])]), at, 'Text', 'V2').ops).toMatchObject([{ track: 'V2' }])
    expect(addTextOps(seq([busy, track('V2', 'video', [])]), at, 'Text', 'V1').ops).toMatchObject([{ track: 'V2' }])
  })
})

describe('the text library', () => {
  it('shows the templates only, and adds one at the playhead with words in the language of the app', async () => {
    open([track('V1', 'video', [])], { playhead: 45, lang: 'ko' })
    render(<TextLibrary />)
    const tile = await screen.findByRole('button', { name: '첫 문구' })
    expect(screen.queryByText('Counter')).toBeNull()
    fireEvent.doubleClick(tile)
    await waitFor(() => expect(edits.length).toBe(1))
    expect(posted).toEqual(['/api/scene-examples/text-hook.html/use'])
    const item = now().tracks[0]!.items[0] as SceneItem
    expect(item).toMatchObject({ start: 45, duration: 90, src: 'scenes/text-hook.html' })
    expect(item.props.text).toContain('비결')
    expect(item.props.boxColor).toBe('#ffffff')
    expect(useStudio.getState().selection).toEqual([item.id])
  })
})

describe('the fields in the inspector', () => {
  const shown = async (item = scene('a', 0, 100)) => {
    open([track('V1', 'video', [item])], { selection: ['a'] })
    render(<TextFields />)
    return screen.findByRole('textbox', { name: 'Text' })
  }
  it('change the props of the scene, one edit each, and what is typed shows on the picture before it is kept', async () => {
    const text = await shown()
    fireEvent.change(text, { target: { value: 'Hello' } })
    expect(edits).toEqual([])
    expect(withDraft({ type: 'scene', itemId: 'a', props: { text: 'Hi', size: 100 } }, useDraft.getState().on).props).toEqual({ text: 'Hello', size: 100 })
    fireEvent.blur(text)
    expect(edits.length).toBe(1)
    expect(props()).toEqual({ text: 'Hello', size: 100 })
    fireEvent.click(screen.getByRole('checkbox', { name: 'Box' }))
    fireEvent.click(screen.getByRole('radio', { name: 'Bottom right' }))
    expect(props()).toEqual({ text: 'Hello', size: 100, box: true, place: 'bottom-right' })
    expect(edits.length).toBe(3)
  })
  it('a place of the nine is a label to click, and the one taken shows', async () => {
    await shown()
    const at = (name: string) => screen.getByRole('radio', { name }).closest('label')!
    expect(screen.getByRole('radiogroup').querySelectorAll('label').length).toBe(9)
    fireEvent.click(at('Top left'))
    expect(props()).toMatchObject({ place: 'top-left' })
    expect(at('Top left').className).toBe('on')
    expect(at('Bottom right').className).toBe('')
  })
  it('Escape puts back what was there', async () => {
    const text = await shown()
    fireEvent.change(text, { target: { value: 'Hello' } })
    fireEvent.keyDown(text, { key: 'Escape' })
    fireEvent.blur(text)
    expect(edits).toEqual([])
    expect(useDraft.getState().on).toBeNull()
    expect((text as HTMLTextAreaElement).value).toBe('Hi')
  })
  it('a scene without fields shows none, and a locked track takes no edits', async () => {
    open([track('V1', 'video', [scene('a', 0, 100, { src: 'scenes/bare.html' })])], { selection: ['a'] })
    const { container } = render(<TextFields />)
    await new Promise((r) => setTimeout(r, 20))
    expect(container.innerHTML).toBe('')
    cleanup()
    open([track('V1', 'video', [scene('a', 0, 100)], { locked: true })], { selection: ['a'] })
    render(<TextFields />)
    expect(((await screen.findByRole('textbox', { name: 'Text' })) as HTMLTextAreaElement).disabled).toBe(true)
  })
})

describe('A title just added', () => {
  it('shows: the paused playhead goes to where all of it is in; one that is playing, or a place given, is left alone', async () => {
    open([track('V1', 'video', [])], { playhead: 30, playing: false })
    await addText('text-plain.html')
    const it0 = edits[0]!.flatMap((o) => (o.op === 'addItem' ? [o.item as SceneItem] : []))[0]!
    expect(it0.start).toBe(30)
    expect(useStudio.getState().playhead).toBe(30 + restFrame(it0.duration))
    for (const [state, place] of [[{ playhead: 30, playing: true }, {}], [{ playhead: 30, playing: false }, { at: 400 }]] as const) {
      open([track('V1', 'video', [])], state)
      await addText('text-plain.html', place)
      expect(edits).toHaveLength(1)
      expect(useStudio.getState().playhead).toBe(30)
    }
  })
})

describe('A tile', () => {
  it('stands still for someone who asked for less motion', async () => {
    vi.stubGlobal('matchMedia', (q: string) => ({ matches: q.includes('reduce'), media: q, addEventListener() {}, removeEventListener() {} }))
    open([track('V1', 'video', [])], { lang: 'en' })
    render(<TextLibrary />)
    const tile = (await screen.findByRole('button', { name: 'Hook' })).closest('.words-tile')!
    await waitFor(() => expect(tile.querySelectorAll('iframe')).toHaveLength(1))
    fireEvent.pointerEnter(tile)
    expect(tile.querySelectorAll('iframe')).toHaveLength(1)
  })

  it('rests on a page of its own; the pointer lays a fresh one over it, played from the start each round', async () => {
    open([track('V1', 'video', [])], { lang: 'en' })
    render(<TextLibrary />)
    const tile = (await screen.findByRole('button', { name: 'Hook' })).closest('.words-tile')!
    const pages = () => [...tile.querySelectorAll('iframe')]
    await waitFor(() => expect(pages()).toHaveLength(1))
    const [resting] = pages()
    // A scene's page only goes forward: each answers for frames that never go back.
    const asked = new Map<HTMLIFrameElement, number[]>()
    const listen = () => {
      for (const p of pages()) {
        if (asked.has(p)) continue
        const seen: number[] = []
        asked.set(p, seen)
        vi.spyOn(p.contentWindow!, 'postMessage').mockImplementation(((d: { frame: number }) => {
          seen.push(d.frame)
          window.dispatchEvent(new MessageEvent('message', { source: p.contentWindow, data: { type: 'ovs:seeked', frame: d.frame } }))
        }) as never)
        fireEvent.load(p)
      }
    }
    listen()
    expect(asked.get(resting!)).toEqual([restFrame(90)])
    let clock = 0
    let tick: FrameRequestCallback | null = null
    vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => ((tick = cb), 1))
    vi.stubGlobal('cancelAnimationFrame', () => (tick = null))
    const run = (ms: number) => act(() => void tick?.((clock += ms)))
    fireEvent.pointerEnter(tile)
    expect(pages()).toHaveLength(2)
    listen()
    const first = pages()[1]!
    run(0)
    run(1000)
    expect(asked.get(first)).toEqual([0, 30])
    run(2100)
    expect(pages()).toHaveLength(2)
    expect(pages()[1]).not.toBe(first)
    listen()
    run(0)
    expect(asked.get(pages()[1]!)).toEqual([0])
    fireEvent.pointerLeave(tile)
    expect(pages()).toEqual([resting])
    expect(asked.get(resting!)).toEqual([restFrame(90)])
  })

  it('asks its page for one frame at a time, and ends on the last one asked for', () => {
    const sent: number[] = []
    const q = oneAtATime((f) => sent.push(f))
    q.want(1)
    q.want(2)
    q.want(3)
    expect(sent).toEqual([1])
    q.done()
    expect(sent).toEqual([1, 3])
    q.done()
    expect(sent).toEqual([1, 3])
    q.want(3)
    expect(sent).toEqual([1, 3])
    q.want(4)
    expect(sent).toEqual([1, 3, 4])
  })
})
