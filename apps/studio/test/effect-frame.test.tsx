// The preview's effect frame (stage 3, Task 13): a clip with page effects plays through the core-served effect host in
// a sandboxed iframe. The host's window is jsdom's (it loads nothing): what the studio posts to it is captured, and
// its answers are posted to the studio's window with the iframe's window as their source.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, render, waitFor } from '@testing-library/react'
import { CARDS_RETRY_MS, EffectFrame, effectContexts, effectHostMemory, HELD_LOADING_MS, HOST_HANG_MS, HOST_RETRY_MS, hostOrigin, MAX_EFFECT_CONTEXTS, pickEffectHosts, resetEffectCards, MAX_EFFECT_HOSTS } from '../src/preview/EffectFrame'
import { Preview, resetSpeedMedia } from '../src/preview/Preview'
import { effectCrop, layersAt, placeStyle, SEEK_INTO_FRAME, shownClocks, videoClocks, type LayerSource, type PlayerLayer } from '../src/preview/player'
import { EFFECT_COALESCE_MS, useStudio } from '../src/store'
import { en } from '../src/i18n/en'
import { ko } from '../src/i18n/ko'
import { buildFixture } from './fixtures'
import { withSpeed } from '@ovs/project/timemap'

type Paged = Extract<PlayerLayer, { type: 'video' | 'image' }>

const CARDS = [
  { use: 'effects/글리치 효과.html', path: 'effects/글리치 효과.html', name: '글리치 효과', title: 'Glitch', about: '', alpha: false, settings: [{ name: 'amount', kind: 'number', min: 0, max: 1, default: 0.5 }], ko: { title: '글리치', about: '' } },
  { use: 'effects/물결', path: 'effects/물결', name: '물결', title: 'Ripple', about: '', alpha: false, settings: [] },
  { use: 'effects/x.html', path: 'effects/x.html', name: 'x', title: 'X', about: '', alpha: false, settings: [] },
]

let fetches: string[] = []
beforeEach(() => {
  fetches = []
  resetEffectCards()
  resetSpeedMedia()
  useStudio.setState({ effectVersions: {}, lang: 'en', dir: 'C:/p' })
  vi.stubGlobal('fetch', async (url: string) => {
    const u = String(url)
    fetches.push(u)
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (u === '/api/session') return ok({ mediaToken: 'tok en' })
    if (u === '/api/effects') return ok({ builtin: [], kept: [], project: CARDS })
    return ok({ jobs: [], comments: [], history: { entries: [], runs: [] }, agents: [] })
  })
  HTMLMediaElement.prototype.pause = () => undefined
  HTMLMediaElement.prototype.play = async () => undefined
})
afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
  vi.useRealTimers()
  resetEffectCards()
})

/** The fixture with clip `id` given page effects (and `edit`ed). */
function paged(effects: string[], edit: (c: any) => void = () => undefined, id = 'clipA'): LayerSource {
  const f = buildFixture()
  const seqs = structuredClone(f.sequences)
  const track = seqs.get(f.seqId)!.tracks.find((t) => t.items.some((i) => i.id === id))!
  const at = track.items.findIndex((i) => i.id === id)
  const clip = structuredClone(track.items[at]) as any
  clip.effects = effects.map((effect, i) => ({ id: `fx${i}`, effect, on: true, settings: i === 0 ? { amount: 0.25 } : {} }))
  edit(clip)
  track.items[at] = clip
  // The open project holds these clips (what the frames' shared state is kept to).
  useStudio.setState({ sequences: seqs, currentSequence: f.seqId })
  return { project: structuredClone(f.project), sequences: seqs, currentSequence: f.seqId }
}
/** clipA and clipB both on `effects/x.html`, and clipC (a copy of clipB playing asset a, on its own track) on `effects/물결`. */
function threeClips(): LayerSource {
  const s = paged(['effects/x.html'])
  const seq = s.sequences.get(s.currentSequence!)!
  const b = seq.tracks[1]!.items[0] as any
  b.effects = [{ id: 'fxb', effect: 'effects/x.html', on: true, settings: {} }]
  const c = { ...structuredClone(b), id: 'clipC', asset: 'a', effects: [{ id: 'fxc', effect: 'effects/물결', on: true, settings: {} }] }
  seq.tracks.push({ ...seq.tracks[1]!, id: 'tc', items: [c] })
  useStudio.setState({ sequences: new Map(s.sequences) })
  return s
}
const layerOf = (s: LayerSource, frame: number, id = 'clipA') => layersAt(frame, s).find((l) => l.itemId === id && (l.type === 'video' || l.type === 'image')) as Paged

/** Mounts a frame; resolves the host iframe once the effect cards are read, with its posts captured. */
async function mount(layer: Paged, props: Partial<Parameters<typeof EffectFrame>[0]> = {}) {
  const base = { layer, mt: 'tok en', W: 1920, H: 1080, stageW: 960, fps: 30, rate: 0, ...props }
  const r = render(<EffectFrame {...base} />)
  const frame = await waitFor(() => {
    const f = r.container.querySelector('iframe')
    expect(f).toBeTruthy()
    return f!
  })
  const posted: any[] = []
  const transfers: unknown[][] = []
  vi.spyOn(frame.contentWindow!, 'postMessage').mockImplementation(((data: unknown, _o: string, transfer?: unknown[]) => {
    posted.push(data)
    transfers.push(transfer ?? [])
  }) as any)
  const rerender = (p: Partial<Parameters<typeof EffectFrame>[0]>) => r.rerender(<EffectFrame {...base} {...p} />)
  return { ...r, frame, posted, transfers, rerender, base }
}
/** The clock the studio steers videos by (`performance.now`), moved by hand: how long the test takes says nothing. */
function handClock() {
  let now = performance.now()
  vi.spyOn(performance, 'now').mockImplementation(() => now)
  return { pass: (ms: number) => void (now += ms) }
}
/** The host answering the studio. */
const answer = (frame: HTMLIFrameElement, data: unknown) =>
  act(() => {
    window.dispatchEvent(new MessageEvent('message', { data, source: frame.contentWindow as Window }))
  })
const frames = (posted: any[]) => posted.filter((m) => m.type === 'ovs:host-frame')
/** An effect page written again (fake timers): the store's burst is told, and the effects read again. */
async function changeEffect(path: string, version: string) {
  act(() => useStudio.getState().handleEvent({ type: 'effect', path, version }))
  act(() => vi.advanceTimersByTime(EFFECT_COALESCE_MS + 1))
  await act(async () => {
    await vi.advanceTimersByTimeAsync(10)
  })
}

describe('the effect frame', () => {
  it('posts_init_with_effect_urls_and_source', async () => {
    const s = paged(['effects/글리치 효과.html', 'effects/물결'])
    const { frame, posted } = await mount(layerOf(s, 10))
    expect(frame.getAttribute('sandbox')).toBe('allow-scripts')
    // On a site of its own (its set of pages': a process of its own in Chromium), at the core's port.
    const o = hostOrigin(JSON.stringify([['effects/글리치 효과.html', ''], ['effects/물결', '']]))
    expect(o).toMatch(/^http:\/\/fx[0-9a-z]+\.localhost:3000$/)
    expect(frame.getAttribute('src')).toBe(`${o}/media/effect-host?mt=tok%20en`)
    // W×H, drawn to fit the stage as scene frames are.
    expect(frame.style.width).toBe('1920px')
    expect(frame.style.transform).toBe('scale(0.5)')
    act(() => frame.dispatchEvent(new Event('load')))
    const init = posted.find((m) => m.type === 'ovs:host-init')
    // Its pages and the clip's proxy come from that site too (the host's CSP lets it reach only its own origin).
    expect(init.config).toMatchObject({ w: 1920, h: 1080, fps: 30, input: 'video' })
    expect(init.config.effects).toEqual([
      { url: `${o}/media/__ovs__/tok%20en/effects/${encodeURIComponent('글리치 효과.html')}?effect=1`, specs: CARDS[0]!.settings },
      // A folder effect loads at its folder, with the slash, so its own files resolve inside it.
      { url: `${o}/media/__ovs__/tok%20en/effects/${encodeURIComponent('물결')}/?effect=1`, specs: [] },
    ])
    expect(init.source).toEqual({ url: `${o}/media/cache/proxies/a.mp4?mt=tok%20en` })
    // grade.frag always goes along (a first colour edit must not remount the host); a clip with no colour block and
    // no flash sends no uniforms, so no grade pass is drawn.
    expect(init.config.grade.frag).toContain('uWashAmount')
    answer(frame, { type: 'ovs:host-ready' })
    expect(frames(posted)[0].grade).toBeUndefined()
    cleanup()

    // A clip that grades: each frame brings its uniforms.
    const g = paged(['effects/x.html'], (c) => (c.color = { exposure: 1 }))
    const graded = await mount(layerOf(g, 10))
    act(() => graded.frame.dispatchEvent(new Event('load')))
    const gi = graded.posted.find((m) => m.type === 'ovs:host-init')
    expect(gi.config.grade.frag).toContain('uWashAmount')
    answer(graded.frame, { type: 'ovs:host-ready' })
    expect(frames(graded.posted)[0].grade.uExposure).toBe(1)
  })

  it('hears a host that answers the moment its frame is in the page', async () => {
    // The host starts to load as soon as React puts its frame in the page, and may answer before React runs the
    // passive effects of that render (a busy machine): that answer is not lost. A microtask is always before them.
    const posted: any[] = []
    const seen = new MutationObserver(() => {
      const f = document.querySelector('iframe')
      if (!f) return
      seen.disconnect()
      vi.spyOn(f.contentWindow!, 'postMessage').mockImplementation(((d: unknown) => posted.push(d)) as any)
      f.dispatchEvent(new Event('load'))
      window.dispatchEvent(new MessageEvent('message', { data: { type: 'ovs:host-ready' }, source: f.contentWindow as Window }))
    })
    seen.observe(document.body, { childList: true, subtree: true })
    render(<EffectFrame layer={layerOf(paged(['effects/x.html']), 10)} mt="tok en" W={1920} H={1080} stageW={960} fps={30} rate={0} />)
    await waitFor(() => expect(posted.map((m) => m.type)).toContain('ovs:host-init'))
    expect(frames(posted)).toHaveLength(1)
  })

  it('accepts host answers only from its own iframe', async () => {
    const { frame, posted } = await mount(layerOf(paged(['effects/x.html']), 10))
    act(() => frame.dispatchEvent(new Event('load')))
    // Ready from someone else (the studio's own window): nothing is sent.
    act(() => {
      window.dispatchEvent(new MessageEvent('message', { data: { type: 'ovs:host-ready' }, source: window }))
    })
    expect(frames(posted)).toHaveLength(0)
    answer(frame, { type: 'ovs:host-ready' })
    expect(frames(posted)).toHaveLength(1)
  })

  it('paused_frame_waits_for_drawn', async () => {
    const s = paged(['effects/x.html'])
    const { frame, posted, rerender } = await mount(layerOf(s, 10))
    act(() => frame.dispatchEvent(new Event('load')))
    answer(frame, { type: 'ovs:host-ready' })
    const first = frames(posted)
    expect(first).toHaveLength(1)
    expect(first[0]).toMatchObject({ frame: 10, time: 10 / 30, sourceFrame: 10, props: [{ amount: 0.25 }] })
    // Paused: the video is seeked to the frame and stays paused.
    expect(first[0].clock).toEqual({ seek: 10 / 30 + SEEK_INTO_FRAME, rate: 1, play: false })
    // Two more frames while the first is drawn: none is sent yet; the latest goes once it is drawn.
    rerender({ layer: layerOf(s, 11) })
    rerender({ layer: layerOf(s, 12) })
    expect(frames(posted)).toHaveLength(1)
    answer(frame, { type: 'ovs:host-drawn', frame: 10, time: 10 / 30, picture: { w: 960, h: 540 } })
    const after = frames(posted)
    expect(after).toHaveLength(2)
    expect(after[1]).toMatchObject({ frame: 12, clock: { seek: 12 / 30 + SEEK_INTO_FRAME, play: false } })
    // The same frame again sends nothing.
    answer(frame, { type: 'ovs:host-drawn', frame: 12, time: 12 / 30, picture: { w: 960, h: 540 } })
    rerender({ layer: layerOf(s, 12) })
    expect(frames(posted)).toHaveLength(2)
  })

  it('playing_sends_clock_from_mediaStep', async () => {
    // A 0.5x clip playing at the transport's 1x: its video plays at 0.5 (mediaStep's rate), each frame's values go
    // without waiting (the host draws each new video frame with the latest), seeked only when it has drifted.
    const s = paged(['effects/x.html'], (c) => Object.assign(c, withSpeed(c, 0.5, null)))
    const { frame, posted, rerender } = await mount(layerOf(s, 20), { rate: 1 })
    const clock = handClock()
    act(() => frame.dispatchEvent(new Event('load')))
    answer(frame, { type: 'ovs:host-ready' })
    const l = layerOf(s, 20) as Extract<PlayerLayer, { type: 'video' }>
    const [f0] = frames(posted)
    expect(f0.clock).toEqual({ seek: l.playSec + SEEK_INTO_FRAME, rate: 0.5, play: true })
    clock.pass(5)
    rerender({ layer: layerOf(s, 21), rate: 1 })
    const [, f1] = frames(posted)
    expect(f1).toMatchObject({ frame: 21, clock: { play: true } })
    // The playhead moved a frame in 5 ms: the video is most of a frame behind, caught up by a nudge (1/30 s behind:
    // 1/30 faster), not a seek.
    expect(f1.clock.rate).toBeGreaterThan(0.5)
    expect(f1.clock.rate).toBeLessThanOrEqual(0.5 * (1 + 1 / 30) + 1e-9)
    expect(f1.clock.seek).toBeUndefined()
    // The host says where its video really is: one that started late is behind, and is seeked to the clock again.
    answer(frame, { type: 'ovs:host-drawn', frame: 21, time: 0.7, picture: { w: 960, h: 540 }, mediaTime: 0.05 })
    const l21 = layerOf(s, 21) as Extract<PlayerLayer, { type: 'video' }>
    expect(frames(posted).at(-1)).toMatchObject({ frame: 21, clock: { seek: l21.playSec + SEEK_INTO_FRAME, play: true } })
    // A drawn frame posted before that seek says nothing of the video now.
    answer(frame, { type: 'ovs:host-drawn', frame: 20, time: 0.7, picture: { w: 960, h: 540 }, mediaTime: 0.05 })
    rerender({ layer: layerOf(s, 23), rate: 1 })
    expect(frames(posted).at(-1).clock.seek).toBeUndefined()
    // Paused on a later frame: the video pauses and lands on that frame.
    rerender({ layer: layerOf(s, 24), rate: 0 })
    const last = frames(posted).at(-1)
    expect(last).toMatchObject({ frame: 24, clock: { play: false, rate: 1 } })
    expect(last.clock.seek).toBeCloseTo((layerOf(s, 24) as any).mediaSec + SEEK_INTO_FRAME, 9)
  })

  it('above 16x the host video steps: each frame seeked, paused, the next once it is drawn', async () => {
    // A 4x clip at the transport's 8x: 32x, past what Chromium plays.
    const s = paged(['effects/x.html'], (c) => Object.assign(c, withSpeed(c, 4, null)))
    const { frame, posted, rerender } = await mount(layerOf(s, 20), { rate: 8 })
    act(() => frame.dispatchEvent(new Event('load')))
    answer(frame, { type: 'ovs:host-ready' })
    const at = (f: number) => (layerOf(s, f) as Extract<PlayerLayer, { type: 'video' }>).mediaSec
    expect(frames(posted)[0].clock).toEqual({ seek: at(20) + SEEK_INTO_FRAME, rate: 1, play: false })
    rerender({ layer: layerOf(s, 21), rate: 8 })
    rerender({ layer: layerOf(s, 22), rate: 8 })
    expect(frames(posted)).toHaveLength(1)
    answer(frame, { type: 'ovs:host-drawn', frame: 20, time: 0, picture: { w: 960, h: 540 } })
    expect(frames(posted).at(-1)).toMatchObject({ frame: 22, clock: { seek: at(22) + SEEK_INTO_FRAME, play: false } })
    // At 16x it plays again.
    answer(frame, { type: 'ovs:host-drawn', frame: 22, time: 0, picture: { w: 960, h: 540 } })
    rerender({ layer: layerOf(s, 23), rate: 4 })
    expect(frames(posted).at(-1)).toMatchObject({ frame: 23, clock: { play: true } })
  })

  it('image_clip_posts_one_bitmap', async () => {
    const made: { el: unknown; opts: unknown }[] = []
    vi.stubGlobal('createImageBitmap', async (el: unknown, opts: unknown) => {
      const b = { width: 64, height: 32, close: () => undefined }
      made.push({ el, opts })
      return b
    })
    const s = paged(['effects/x.html'])
    s.project!.assets.img = { ...s.project!.assets.a!, id: 'img', kind: 'image', path: 'media/logo.png', proxy: null, hasAudio: false }
    ;(s.sequences.get(s.currentSequence!)!.tracks[0]!.items[0] as any).asset = 'img'
    const img = document.createElement('img')
    Object.defineProperty(img, 'naturalWidth', { value: 64 })
    Object.defineProperty(img, 'naturalHeight', { value: 32 })
    Object.defineProperty(img, 'complete', { value: true })
    const { frame, posted, transfers, rerender } = await mount(layerOf(s, 10), { mediaEl: img })
    act(() => frame.dispatchEvent(new Event('load')))
    expect(posted.find((m) => m.type === 'ovs:host-init').config.input).toBe('bitmap')
    expect(posted.find((m) => m.type === 'ovs:host-init').source).toBeUndefined()
    answer(frame, { type: 'ovs:host-ready' })
    await waitFor(() => expect(frames(posted)).toHaveLength(1))
    const [f0] = frames(posted)
    expect(f0.bitmap).toBeTruthy()
    expect(transfers[posted.indexOf(f0)]).toEqual([f0.bitmap])
    expect(made).toEqual([{ el: img, opts: { premultiplyAlpha: 'none' } }])
    for (const f of [11, 12]) {
      answer(frame, { type: 'ovs:host-drawn', frame: f - 1, time: 0, picture: { w: 64, h: 32 } })
      rerender({ layer: layerOf(s, f), mediaEl: img })
      await waitFor(() => expect(frames(posted)).toHaveLength(f - 9))
    }
    // One picture for the whole clip: the host keeps it.
    expect(frames(posted).filter((m) => m.bitmap)).toHaveLength(1)
    expect(made).toHaveLength(1)
  })

  it('bitmap mode: a playing video posts its values with its pictures, not between them', async () => {
    vi.stubGlobal('createImageBitmap', async () => ({ width: 4, height: 4, close: () => undefined }))
    const s = paged(['effects/x.html'], undefined, 'clipB') // no proxy: bitmaps
    const v = document.createElement('video')
    Object.defineProperty(v, 'readyState', { value: 4 })
    Object.defineProperty(v, 'videoWidth', { value: 4 })
    let paused = false
    Object.defineProperty(v, 'paused', { get: () => paused })
    const { frame, posted, rerender } = await mount(layerOf(s, 110, 'clipB'), { mediaEl: v, rate: 1 })
    act(() => frame.dispatchEvent(new Event('load')))
    answer(frame, { type: 'ovs:host-ready' })
    await waitFor(() => expect(frames(posted)).toHaveLength(1))
    answer(frame, { type: 'ovs:host-drawn', frame: 10, time: 0, picture: { w: 4, h: 4 } })
    // The playhead moves on before the video's next picture: nothing is drawn in between.
    rerender({ layer: layerOf(s, 111, 'clipB'), mediaEl: v, rate: 1 })
    expect(frames(posted)).toHaveLength(1)
    act(() => v.dispatchEvent(new Event('seeked')))
    await waitFor(() => expect(frames(posted)).toHaveLength(2))
    expect(frames(posted)[1]).toMatchObject({ frame: 11 })
    expect(frames(posted)[1].bitmap).toBeTruthy()
    paused = true
  })

  it('a_failing_effect_shows_a_badge', async () => {
    const { frame, container, getByText } = await mount(layerOf(paged(['effects/x.html', 'effects/글리치 효과.html']), 10))
    act(() => frame.dispatchEvent(new Event('load')))
    answer(frame, { type: 'ovs:host-ready' })
    // Not drawn yet: it says it is loading, and the clip's own picture shows meanwhile (the frame is hidden).
    expect(getByText(en.preview.loadingEffect)).toBeTruthy()
    const box = container.querySelector('[data-testid="effect-clipA"]') as HTMLElement
    expect(box.style.visibility).toBe('hidden')
    answer(frame, { type: 'ovs:host-drawn', frame: 10, time: 0, picture: { w: 1920, h: 1080 } })
    expect(box.style.visibility).toBe('')
    answer(frame, { type: 'ovs:host-error', effect: 1, message: 'boom at frame 10' })
    const badge = getByText(en.preview.effectFailed('Glitch'))
    expect(badge.getAttribute('title')).toBe('boom at frame 10')
    // The frame keeps showing (the failing effect passes its input through).
    expect(box.style.visibility).toBe('')
    expect(container.querySelector('iframe')).toBe(frame)
    cleanup()

    // In Korean, the effect's Korean title.
    useStudio.setState({ lang: 'ko' })
    const k = await mount(layerOf(paged(['effects/글리치 효과.html']), 10))
    answer(k.frame, { type: 'ovs:host-error', effect: 0, message: 'boom' })
    expect(k.getByText(ko.preview.effectFailed('글리치'))).toBeTruthy()
  })

  it('a page the effects read has not got is skipped and said as a failed one, not as loading', async () => {
    // effects/gone.html is not in the project (CARDS has no such page); it comes first, with a setting.
    const { frame, posted, getByText } = await mount(layerOf(paged(['effects/gone.html', 'effects/x.html']), 10))
    act(() => frame.dispatchEvent(new Event('load')))
    const init = posted.find((m) => m.type === 'ovs:host-init')
    expect(init.config.effects.map((e: { url: string }) => e.url)).toEqual([expect.stringContaining('/effects/x.html?effect=1')])
    const badge = getByText(en.preview.effectFailed('gone'))
    expect(badge.getAttribute('title')).toBe(en.preview.effectMissing('effects/gone.html'))
    // Each frame's props are the running pages' only.
    answer(frame, { type: 'ovs:host-ready' })
    expect(frames(posted)).toHaveLength(1)
    expect(frames(posted)[0].props).toEqual([{}])
    // The host's effect index is among the pages it runs.
    answer(frame, { type: 'ovs:host-error', effect: 0, message: 'boom' })
    expect(getByText(en.preview.effectFailed('X'))).toBeTruthy()
  })

  it('a clip whose every page is missing runs no host: its own picture shows, with the badge', async () => {
    const r = render(<EffectFrame layer={layerOf(paged(['effects/gone.html']), 10)} mt="m" W={1920} H={1080} stageW={960} fps={30} rate={0} />)
    await waitFor(() => expect(r.getByText(en.preview.effectFailed('gone'))).toBeTruthy())
    expect(r.container.querySelector('iframe')).toBeNull()
    expect(r.queryByText(en.preview.loadingEffect)).toBeNull()
    // In Korean too.
    act(() => useStudio.setState({ lang: 'ko' }))
    expect(r.getByText(ko.preview.effectFailed('gone')).getAttribute('title')).toBe(ko.preview.effectMissing('effects/gone.html'))
  })

  it('a host that stops answering (a page that never yields freezes it) is let go: the clip shows without effects', async () => {
    const { frame, container, queryByText } = await mount(layerOf(paged(['effects/x.html']), 10))
    vi.useFakeTimers()
    act(() => frame.dispatchEvent(new Event('load')))
    answer(frame, { type: 'ovs:host-ready' })
    answer(frame, { type: 'ovs:host-drawn', frame: 10, time: 0, picture: { w: 1920, h: 1080 } })
    expect(queryByText(en.preview.effectsUnavailable)).toBeNull()
    // Waiting for its own page longer than the pages' hold timeout and its grace, the host would have said so.
    act(() => vi.advanceTimersByTime(HOST_HANG_MS - 1000))
    expect(container.querySelector('iframe')).toBe(frame)
    // Nothing more posted (paused, same frame): nothing waits, so nothing is hung.
    act(() => vi.advanceTimersByTime(5000))
    expect(container.querySelector('iframe')).toBe(frame)
  })

  it('a host with a frame unanswered past the hang time is dropped with a badge', async () => {
    const s = paged(['effects/x.html'])
    const { frame, container, getByText, rerender } = await mount(layerOf(s, 10))
    vi.useFakeTimers()
    act(() => frame.dispatchEvent(new Event('load')))
    answer(frame, { type: 'ovs:host-ready' })
    act(() => vi.advanceTimersByTime(HOST_HANG_MS - 1000))
    // Scrubbing meanwhile does not count as an answer.
    rerender({ layer: layerOf(s, 11) })
    expect(container.querySelector('iframe')).toBe(frame)
    act(() => vi.advanceTimersByTime(2000))
    expect(container.querySelector('iframe')).toBeNull()
    expect(getByText(en.preview.effectsUnavailable).getAttribute('title')).toBe(en.preview.effectHung)
    // It stays down.
    act(() => vi.advanceTimersByTime(HOST_HANG_MS * 2))
    expect(container.querySelector('iframe')).toBeNull()
    expect(container.querySelector('[data-testid="effect-clipA"]')).toBeNull()
    // Another effect's page changing is not this one changing: it stays down.
    await changeEffect('effects/other.html', 'o1')
    expect(container.querySelector('iframe')).toBeNull()
    // Once its own page changes (the agent rewrote the one that never yields), a fresh host is tried.
    await changeEffect('effects/x.html', 'fixed')
    expect(container.querySelector('iframe')).toBeTruthy()
    expect(container.querySelector('iframe')).not.toBe(frame)
  })

  it('the blame stays when its frame is mounted again (left the window, came back)', async () => {
    const s = paged(['effects/x.html'])
    const { frame, container, unmount } = await mount(layerOf(s, 10))
    vi.useFakeTimers()
    act(() => frame.dispatchEvent(new Event('load')))
    answer(frame, { type: 'ovs:host-ready' })
    act(() => vi.advanceTimersByTime(HOST_HANG_MS + 20))
    expect(container.querySelector('iframe')).toBeNull()
    unmount()
    const again = render(<EffectFrame layer={layerOf(s, 12)} mt="tok en" W={1920} H={1080} stageW={960} fps={30} rate={0} />)
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10)
    })
    expect(again.container.querySelector('iframe')).toBeNull()
    expect(again.getByText(en.preview.effectsUnavailable)).toBeTruthy()
  })

  it('turning the blamed set\'s effect off while another stays on clears the blame', async () => {
    const s = paged(['effects/x.html', 'effects/물결'])
    const { frame, container, rerender } = await mount(layerOf(s, 10))
    vi.useFakeTimers()
    act(() => frame.dispatchEvent(new Event('load')))
    answer(frame, { type: 'ovs:host-ready' })
    act(() => vi.advanceTimersByTime(HOST_HANG_MS + 20))
    expect(container.querySelector('iframe')).toBeNull()
    const off = paged(['effects/x.html', 'effects/물결'], (c) => (c.effects[0].on = false))
    rerender({ layer: layerOf(off, 10) })
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10)
    })
    expect(container.querySelector('iframe')).toBeTruthy()
  })

  it('every host running the frozen set goes down with it; another set that freezes goes down too, on its own', async () => {
    const props = { mt: 'tok en', W: 1920, H: 1080, stageW: 960, fps: 30, rate: 0 }
    const a = threeClips()
    const b = a
    const c = a
    const r = render(
      <>
        <EffectFrame {...props} layer={layerOf(a, 110)} key="a" />
        <EffectFrame {...props} layer={layerOf(b, 110, 'clipB')} key="b" />
      </>,
    )
    const [a0, b0] = await waitFor(() => {
      const f = [...r.container.querySelectorAll('iframe')]
      expect(f).toHaveLength(2)
      return f
    })
    vi.useFakeTimers()
    act(() => a0!.dispatchEvent(new Event('load')))
    act(() => b0!.dispatchEvent(new Event('load')))
    answer(a0!, { type: 'ovs:host-ready' })
    answer(b0!, { type: 'ovs:host-ready' })
    answer(b0!, { type: 'ovs:host-drawn', frame: 10, time: 0, picture: { w: 1, h: 1 } })
    // clipA's frame is never answered: clipA froze; clipB runs the same pages, so it stays down too (one round).
    act(() => vi.advanceTimersByTime(HOST_HANG_MS + 20))
    expect(r.container.querySelectorAll('iframe')).toHaveLength(0)
    expect(r.getAllByText(en.preview.effectsUnavailable)).toHaveLength(2)
    // Another clip freezes while that set is down (its own process): its set goes down too, and the first stays down.
    r.rerender(
      <>
        <EffectFrame {...props} layer={layerOf(a, 110)} key="a" />
        <EffectFrame {...props} layer={layerOf(b, 110, 'clipB')} key="b" />
        <EffectFrame {...props} layer={layerOf(c, 110, 'clipC')} key="c" />
      </>,
    )
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10)
    })
    const c0 = r.container.querySelector('iframe')!
    act(() => c0.dispatchEvent(new Event('load')))
    answer(c0, { type: 'ovs:host-ready' })
    act(() => vi.advanceTimersByTime(HOST_HANG_MS + 20))
    expect(r.container.querySelectorAll('iframe')).toHaveLength(0)
    expect(r.getAllByText(en.preview.effectsUnavailable)).toHaveLength(3)
  })

  it('a hidden window while playing never counts as a frozen host', async () => {
    const s = paged(['effects/x.html'])
    const { frame, container, rerender } = await mount(layerOf(s, 20), { rate: 1 })
    vi.useFakeTimers()
    act(() => frame.dispatchEvent(new Event('load')))
    answer(frame, { type: 'ovs:host-ready' })
    let state = 'hidden'
    const vis = vi.spyOn(document, 'visibilityState', 'get').mockImplementation(() => state as DocumentVisibilityState)
    act(() => document.dispatchEvent(new Event('visibilitychange')))
    // Frames still go now and then (the playhead), but nothing answers while hidden.
    for (let i = 0; i < 6; i++) {
      rerender({ layer: layerOf(s, 21 + i), rate: 1 })
      act(() => vi.advanceTimersByTime(10_000))
    }
    rerender({ layer: layerOf(s, 30), rate: 0 })
    act(() => vi.advanceTimersByTime(HOST_HANG_MS + 10))
    expect(container.querySelector('iframe')).toBe(frame)
    expect(container.textContent).not.toContain(en.preview.effectsUnavailable)
    state = 'visible'
    act(() => document.dispatchEvent(new Event('visibilitychange')))
    answer(frame, { type: 'ovs:host-drawn', frame: 30, time: 1, picture: { w: 1, h: 1 } })
    act(() => vi.advanceTimersByTime(HOST_HANG_MS + 10))
    expect(container.querySelector('iframe')).toBe(frame)
    vis.mockRestore()
  })

  it('a host that failed as a whole is not waited on, and is mounted afresh once', async () => {
    const s = paged(['effects/x.html'])
    const { frame, container, rerender } = await mount(layerOf(s, 10))
    vi.useFakeTimers()
    act(() => frame.dispatchEvent(new Event('load')))
    answer(frame, { type: 'ovs:host-ready' })
    answer(frame, { type: 'ovs:host-error', effect: null, message: 'the WebGL context was lost again, so effects cannot be drawn' })
    // Frames posted to it get no answer (it draws nothing more): that is no freeze.
    rerender({ layer: layerOf(s, 11) })
    act(() => vi.advanceTimersByTime(HOST_RETRY_MS - 100))
    expect(container.querySelector('iframe')).toBe(frame)
    act(() => vi.advanceTimersByTime(200))
    const fresh = container.querySelector('iframe')!
    expect(fresh).not.toBe(frame)
    // Failing again: it stays (with its badge), and nothing counts as frozen.
    act(() => fresh.dispatchEvent(new Event('load')))
    answer(fresh, { type: 'ovs:host-ready' })
    answer(fresh, { type: 'ovs:host-error', effect: null, message: 'lost again' })
    rerender({ layer: layerOf(s, 12) })
    act(() => vi.advanceTimersByTime(HOST_HANG_MS + HOST_RETRY_MS))
    expect(container.querySelector('iframe')).toBe(fresh)
    expect(container.textContent).toContain(en.preview.effectsUnavailable)
  })

  it('paused, a drawn frame\'s video time moves no clock (no seek back and forth)', async () => {
    const s = paged(['effects/x.html'])
    const { frame, posted, rerender } = await mount(layerOf(s, 10))
    act(() => frame.dispatchEvent(new Event('load')))
    answer(frame, { type: 'ovs:host-ready' })
    answer(frame, { type: 'ovs:host-drawn', frame: 10, time: 1 / 3, picture: { w: 1, h: 1 }, mediaTime: 0.2 })
    rerender({ layer: layerOf(s, 10) })
    expect(frames(posted)).toHaveLength(1)
  })

  it('a linked copy with page effects keeps its host video to its original clock while playing', async () => {
    const s = paged(['effects/x.html'], (c) => (c.linkedTo = 'clipB'))
    const l = layerOf(s, 20) as Extract<PlayerLayer, { type: 'video' }>
    expect(l.linkedTo).toBe('clipB')
    const orig = document.createElement('video')
    videoClocks.set('clipB', { el: orig, clock: { base: 0, sign: 1 } })
    try {
      const { frame, posted, rerender } = await mount(l, { rate: 1 })
      handClock() // a slow PC would put the copy off its own clock too
      act(() => frame.dispatchEvent(new Event('load')))
      answer(frame, { type: 'ovs:host-ready' })
      // In step at first; then the original runs 0.2 s ahead: the copy's host video follows it.
      expect(frames(posted)[0].clock.seek).toBeCloseTo(l.playSec + SEEK_INTO_FRAME, 9)
      orig.currentTime = l.playSec + 0.2
      rerender({ layer: layerOf(s, 21), rate: 1 })
      expect(frames(posted).at(-1).clock.seek).toBeCloseTo(l.playSec + 0.2, 6)
    } finally {
      videoClocks.delete('clipB')
    }
  })

  it('a playing host video says where the picture it shows is, for a linked copy to follow', async () => {
    const s = paged(['effects/x.html'])
    const l = layerOf(s, 20) as Extract<PlayerLayer, { type: 'video' }>
    const { frame, posted, rerender, unmount } = await mount(l, { rate: 1 })
    const clock = handClock()
    act(() => frame.dispatchEvent(new Event('load')))
    answer(frame, { type: 'ovs:host-ready' })
    rerender({ layer: layerOf(s, 21), rate: 1 })
    const f = frames(posted).at(-1).frame
    // The host drew a frame of its video a little off the clock (not enough for a seek): the picture shown is where
    // the video is, not where the studio steered it (plus the time since).
    const at = (layerOf(s, 21) as Extract<PlayerLayer, { type: 'video' }>).playSec + 0.012
    answer(frame, { type: 'ovs:host-drawn', frame: f, time: f / 30, picture: { w: 1, h: 1 }, mediaTime: at })
    const shown = shownClocks.get(l.itemId)
    expect(shown).toBeDefined()
    expect(shown!()).toBeCloseTo(at, 9)
    clock.pass(100)
    expect(shown!()).toBeCloseTo(at + 0.1, 9)
    unmount()
    expect(shownClocks.get(l.itemId)).toBeUndefined()
  })

  it('a linked copy keeps to the picture shown of its original, its effect host\'s video, not its hidden element', async () => {
    const s = paged(['effects/x.html'], (c) => (c.linkedTo = 'clipB'))
    const l = layerOf(s, 20) as Extract<PlayerLayer, { type: 'video' }>
    const orig = document.createElement('video')
    orig.currentTime = l.playSec + SEEK_INTO_FRAME // the hidden element is in step
    videoClocks.set('clipB', { el: orig, clock: { base: 0, sign: 1 } })
    shownClocks.set('clipB', () => l.playSec + 0.2) // the original's effect host shows a picture 0.2 s on
    try {
      const { frame, posted, rerender } = await mount(l, { rate: 1 })
      handClock() // a slow PC would put the copy off its own clock too
      act(() => frame.dispatchEvent(new Event('load')))
      answer(frame, { type: 'ovs:host-ready' })
      rerender({ layer: layerOf(s, 21), rate: 1 })
      expect(frames(posted).at(-1).clock.seek).toBeCloseTo(l.playSec + 0.2, 6)
    } finally {
      videoClocks.delete('clipB')
      shownClocks.delete('clipB')
    }
  })

  it('a changed header remounts the host once, with the new settings', async () => {
    const { frame, container } = await mount(layerOf(paged(['effects/x.html']), 10))
    let release!: () => void
    const held = new Promise<void>((r) => (release = r))
    const newCards = CARDS.map((c) => (c.path === 'effects/x.html' ? { ...c, settings: [{ name: 'k', kind: 'number', min: 0, max: 1, default: 1 }] } : c))
    vi.stubGlobal('fetch', async (url: string) => {
      const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
      if (String(url) === '/api/effects') {
        await held
        return ok({ builtin: [], kept: [], project: newCards })
      }
      return ok({})
    })
    act(() => useStudio.getState().handleEvent({ type: 'effect', path: 'effects/x.html', version: 'v2' }))
    await new Promise((r) => setTimeout(r, EFFECT_COALESCE_MS + 30))
    // The new header is still being read: the host runs what it ran.
    expect(container.querySelector('iframe')).toBe(frame)
    release()
    await waitFor(() => expect(container.querySelector('iframe')).not.toBe(frame))
    const next = container.querySelector('iframe')!
    const posted: any[] = []
    vi.spyOn(next.contentWindow!, 'postMessage').mockImplementation(((d: unknown) => posted.push(d)) as any)
    act(() => next.dispatchEvent(new Event('load')))
    expect(posted[0].config.effects[0]).toMatchObject({ url: expect.stringContaining('&v=v2'), specs: [{ name: 'k' }] })
  })

  it('a failed read of the effects says so and is tried again, never run with empty settings', async () => {
    let fail = true
    vi.stubGlobal('fetch', async (url: string) => {
      const u = String(url)
      if (u === '/api/effects') {
        if (fail) return new Response(JSON.stringify({ error: { code: 'Internal', message: 'disk said no' } }), { status: 500 })
        return new Response(JSON.stringify({ builtin: [], kept: [], project: CARDS }), { status: 200 })
      }
      return new Response('{}', { status: 200 })
    })
    const r = render(<EffectFrame layer={layerOf(paged(['effects/x.html']), 10)} mt="tok en" W={1920} H={1080} stageW={960} fps={30} rate={0} />)
    const badge = await waitFor(() => r.getByText(en.preview.effectsNotRead))
    expect(badge.getAttribute('title')).toContain('disk said no')
    expect(r.container.querySelector('iframe')).toBeNull()
    fail = false
    await waitFor(() => expect(r.container.querySelector('iframe')).toBeTruthy(), { timeout: CARDS_RETRY_MS[0]! + 2000 })
  })

  it('the badges of several effect clips stack in one list', async () => {
    const list = document.createElement('div')
    document.body.appendChild(list)
    const props = { mt: 'tok en', W: 1920, H: 1080, stageW: 960, fps: 30, rate: 0, badges: list }
    render(
      <>
        <EffectFrame {...props} layer={layerOf(paged(['effects/x.html']), 10)} />
        <EffectFrame {...props} layer={layerOf(paged(['effects/x.html'], undefined, 'clipB'), 110, 'clipB')} />
      </>,
    )
    await waitFor(() => expect(list.querySelectorAll('.mask-badge')).toHaveLength(2))
    list.remove()
  })

  it('a frozen host leaves the hosts of other page sets running, untouched', async () => {
    // Each set of pages has a process of its own: the frozen one holds only its own hosts.
    const s = paged(['effects/x.html'])
    const b = paged(['effects/물결'], undefined, 'clipB')
    const props = { mt: 'tok en', W: 1920, H: 1080, stageW: 960, fps: 30, rate: 0 }
    const r = render(
      <>
        <EffectFrame {...props} layer={layerOf(s, 10)} />
        <EffectFrame {...props} layer={layerOf(b, 110, 'clipB')} key="b" />
      </>,
    )
    const [a0, b0] = await waitFor(() => {
      const f = [...r.container.querySelectorAll('iframe')]
      expect(f).toHaveLength(2)
      return f
    })
    vi.useFakeTimers()
    for (const f of [a0!, b0!]) act(() => f.dispatchEvent(new Event('load')))
    answer(b0!, { type: 'ovs:host-ready' })
    act(() => vi.advanceTimersByTime(HOST_HANG_MS + 10))
    // clipA's host never answered: it goes, clipB's runs on in the same frame (never mounted again).
    const after = [...r.container.querySelectorAll('iframe')]
    expect(after).toEqual([b0])
    expect(r.getAllByText(en.preview.effectsUnavailable)).toHaveLength(1)
    expect(r.container.querySelector('[data-testid="effect-clipA"]')).toBeNull()
    act(() => vi.advanceTimersByTime(HOST_HANG_MS * 3))
    expect([...r.container.querySelectorAll('iframe')]).toEqual([b0])
  })

  it('each set of pages has a site of its own; a set that froze never comes back into the frozen process', async () => {
    const x = JSON.stringify([['effects/x.html', '']])
    const ripple = JSON.stringify([['effects/물결', '']])
    // Two clips on the same pages share one site; other pages are another.
    expect(hostOrigin(x)).toBe(hostOrigin(x))
    expect(hostOrigin(ripple)).not.toBe(hostOrigin(x))
    const s = paged(['effects/x.html'])
    const { frame, container, rerender } = await mount(layerOf(s, 10))
    const first = hostOrigin(x)
    expect(frame.getAttribute('src')!.startsWith(`${first}/`)).toBe(true)
    vi.useFakeTimers()
    act(() => frame.dispatchEvent(new Event('load')))
    answer(frame, { type: 'ovs:host-ready' })
    act(() => vi.advanceTimersByTime(HOST_HANG_MS + 20))
    expect(container.querySelector('iframe')).toBeNull()
    // Turned off (the set is forgotten), then on again: a fresh host, on a new site (Chrome may still hold the frozen
    // process a while, and would put a frame of the old site in it).
    const off = paged(['effects/x.html'], (c) => (c.effects[0].on = false))
    rerender({ layer: layerOf(off, 10) })
    const on = paged(['effects/x.html'])
    rerender({ layer: layerOf(on, 10) })
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10)
    })
    const fresh = container.querySelector('iframe')!
    expect(fresh).toBeTruthy()
    expect(hostOrigin(x)).not.toBe(first)
    expect(fresh.getAttribute('src')!.startsWith(`${hostOrigin(x)}/`)).toBe(true)
  })

  it('a host that never loads goes down with its own set only (its process is its set\'s)', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true })
    const { container, getByText } = await mount(layerOf(paged(['effects/x.html']), 10))
    const first = container.querySelector('iframe')
    expect(first).toBeTruthy()
    act(() => vi.advanceTimersByTime(HOST_HANG_MS + 10))
    expect(container.querySelector('iframe')).toBeNull()
    expect(getByText(en.preview.effectsUnavailable).getAttribute('title')).toBe(en.preview.effectHung)
  })

  it('crop_uses_reported_picture', async () => {
    // A portrait picture in a landscape frame with 10 % cropped from its left: the page draws the whole frame, so the
    // crop is converted to the frame's share with the picture the host reports.
    const s = paged(['effects/x.html'], (c) => (c.transform = { ...c.transform, cropLeft: 0.1 }))
    const l = layerOf(s, 10)
    const { frame, container } = await mount(l)
    act(() => frame.dispatchEvent(new Event('load')))
    answer(frame, { type: 'ovs:host-ready' })
    answer(frame, { type: 'ovs:host-drawn', frame: 10, time: 0, picture: { w: 1080, h: 1920 } })
    const box = container.querySelector('[data-testid="effect-clipA"]') as HTMLElement
    const crops = effectCrop([0.1, 0, 0, 0], { w: 1080, h: 1920 }, 1920, 1080)
    expect(crops[0]).toBeCloseTo(0.3734375, 9)
    const want = placeStyle({ ...l.values, cropLeft: crops[0], cropRight: 0, cropTop: 0, cropBottom: 0 }, l, { w: 1920, h: 1080 }, 1920, 1080)
    expect(box.style.clipPath).toBe(want.box.clipPath)
    // Full-frame box: the page's output already holds the fitted picture.
    expect(box.style.width).toBe('100%')
  })

  it('an effect event for its page remounts the frame (one reload per effect, however many files changed)', async () => {
    const { frame, container } = await mount(layerOf(paged(['effects/x.html', 'effects/물결']), 10))
    act(() => useStudio.getState().handleEvent({ type: 'effect', path: 'effects/other.html', version: 'o1' }))
    await new Promise((r) => setTimeout(r, EFFECT_COALESCE_MS + 30))
    expect(container.querySelector('iframe')).toBe(frame)
    act(() => useStudio.getState().handleEvent({ type: 'effect', path: 'effects/x.html', version: 'v2' }))
    await waitFor(() => expect(container.querySelector('iframe')).not.toBe(frame))
    const next = container.querySelector('iframe')!
    const posted: any[] = []
    vi.spyOn(next.contentWindow!, 'postMessage').mockImplementation(((d: unknown) => posted.push(d)) as any)
    act(() => next.dispatchEvent(new Event('load')))
    expect(posted[0].config.effects[0].url).toContain('effects/x.html?effect=1&v=v2')
  })
})

describe('fix wave: a host that drew is never blanked', () => {
  /** A frame of clipA that has drawn, with its onShown calls recorded. */
  async function drawnFrame(s: LayerSource) {
    const shown: boolean[] = []
    const onShown = (_id: string, v: boolean) => void shown.push(v)
    const r = await mount(layerOf(s, 10), { onShown })
    act(() => r.frame.dispatchEvent(new Event('load')))
    answer(r.frame, { type: 'ovs:host-ready' })
    answer(r.frame, { type: 'ovs:host-drawn', frame: 10, time: 0, picture: { w: 1920, h: 1080 } })
    expect(shown.at(-1)).toBe(true)
    return { ...r, shown, onShown }
  }
  const boxes = (container: HTMLElement) => [...container.querySelectorAll('[data-testid="effect-clipA"]')] as HTMLElement[]

  it('turning one effect of two off keeps the old host on screen until the new one draws', async () => {
    const s = paged(['effects/x.html', 'effects/글리치 효과.html'])
    const r = await drawnFrame(s)
    const off = paged(['effects/x.html', 'effects/글리치 효과.html'], (c) => (c.effects[1].on = false))
    r.rerender({ layer: layerOf(off, 10), onShown: r.onShown })
    // Two hosts now: the new one loading, the old one still shown; no "loading" badge, the clip's own picture hidden.
    const frames2 = [...r.container.querySelectorAll('iframe')]
    expect(frames2).toHaveLength(2)
    expect(frames2).toContain(r.frame)
    expect(boxes(r.container).some((b) => b.style.visibility === '')).toBe(true)
    expect(r.queryByText(en.preview.loadingEffect)).toBeNull()
    expect(r.shown.slice(r.shown.indexOf(true))).not.toContain(false)
    // The new host runs the one effect left; once it draws, the old one goes.
    const next = frames2.find((f) => f !== r.frame)!
    const posted: any[] = []
    vi.spyOn(next.contentWindow!, 'postMessage').mockImplementation(((d: unknown) => posted.push(d)) as any)
    act(() => next.dispatchEvent(new Event('load')))
    expect(posted[0].config.effects).toHaveLength(1)
    answer(next, { type: 'ovs:host-ready' })
    answer(next, { type: 'ovs:host-drawn', frame: 10, time: 0, picture: { w: 1920, h: 1080 } })
    expect([...r.container.querySelectorAll('iframe')]).toEqual([next])
    expect(boxes(r.container)[0]!.style.visibility).toBe('')
    expect(r.shown.slice(r.shown.indexOf(true))).not.toContain(false)
  })

  it('a new host slow to draw says "Loading effect…" over the held picture after a moment, until its first draw', async () => {
    const s = paged(['effects/x.html', 'effects/글리치 효과.html'])
    const r = await drawnFrame(s)
    vi.useFakeTimers()
    const off = paged(['effects/x.html', 'effects/글리치 효과.html'], (c) => (c.effects[1].on = false))
    r.rerender({ layer: layerOf(off, 10), onShown: r.onShown })
    // A quick host draws before anyone notices: no badge yet.
    act(() => vi.advanceTimersByTime(HELD_LOADING_MS - 1))
    expect(r.queryByText(en.preview.loadingEffect)).toBeNull()
    act(() => vi.advanceTimersByTime(1))
    expect(r.getByText(en.preview.loadingEffect)).toBeTruthy()
    // The held picture stays on screen under the badge: never a blank, never the clip's plain picture.
    const frames2 = [...r.container.querySelectorAll('iframe')]
    expect(frames2).toContain(r.frame)
    expect(boxes(r.container).some((b) => b.style.visibility === '')).toBe(true)
    expect(r.shown.slice(r.shown.indexOf(true))).not.toContain(false)
    // Its first draw clears the badge, and the old host goes.
    const next = frames2.find((f) => f !== r.frame)!
    vi.spyOn(next.contentWindow!, 'postMessage').mockImplementation((() => undefined) as any)
    act(() => next.dispatchEvent(new Event('load')))
    answer(next, { type: 'ovs:host-ready' })
    answer(next, { type: 'ovs:host-drawn', frame: 10, time: 0, picture: { w: 1920, h: 1080 } })
    expect(r.queryByText(en.preview.loadingEffect)).toBeNull()
    expect([...r.container.querySelectorAll('iframe')]).toEqual([next])
  })

  it('a new host that draws within the moment never shows the badge', async () => {
    const s = paged(['effects/x.html', 'effects/글리치 효과.html'])
    const r = await drawnFrame(s)
    vi.useFakeTimers()
    r.rerender({ layer: layerOf(paged(['effects/x.html', 'effects/글리치 효과.html'], (c) => (c.effects[1].on = false)), 10), onShown: r.onShown })
    const next = [...r.container.querySelectorAll('iframe')].find((f) => f !== r.frame)!
    vi.spyOn(next.contentWindow!, 'postMessage').mockImplementation((() => undefined) as any)
    act(() => vi.advanceTimersByTime(HELD_LOADING_MS / 2))
    act(() => next.dispatchEvent(new Event('load')))
    answer(next, { type: 'ovs:host-ready' })
    answer(next, { type: 'ovs:host-drawn', frame: 10, time: 0, picture: { w: 1920, h: 1080 } })
    act(() => vi.advanceTimersByTime(HELD_LOADING_MS * 2))
    expect(r.queryByText(en.preview.loadingEffect)).toBeNull()
  })

  it('a proxy that becomes ready swaps the host without a blank', async () => {
    const s = paged(['effects/x.html'])
    const r = await drawnFrame(s)
    const l = layerOf(s, 10)
    const moved = { ...l, effectSource: { kind: 'video' as const, path: 'cache/speed/other.mp4' } }
    r.rerender({ layer: moved, onShown: r.onShown })
    expect([...r.container.querySelectorAll('iframe')]).toHaveLength(2)
    expect(r.queryByText(en.preview.loadingEffect)).toBeNull()
    expect(r.shown.slice(r.shown.indexOf(true))).not.toContain(false)
  })

  it('the first colour edit keeps the host: it sends the grade with the next frame', async () => {
    const s = paged(['effects/x.html'])
    const r = await drawnFrame(s)
    const g = paged(['effects/x.html'], (c) => (c.color = { exposure: 1 }))
    r.rerender({ layer: layerOf(g, 10), onShown: r.onShown })
    expect([...r.container.querySelectorAll('iframe')]).toEqual([r.frame])
    expect(frames(r.posted).at(-1).grade.uExposure).toBe(1)
    expect(r.queryByText(en.preview.loadingEffect)).toBeNull()
  })

  it("a missing page's badge stays while the effects are read again", async () => {
    const { getByText, queryByText } = await mount(layerOf(paged(['effects/gone.html', 'effects/x.html']), 10))
    expect(getByText(en.preview.effectFailed('gone'))).toBeTruthy()
    let release!: () => void
    const held = new Promise<void>((res) => (release = res))
    vi.stubGlobal('fetch', async (url: string) => {
      if (String(url) === '/api/effects') {
        await held
        return new Response(JSON.stringify({ builtin: [], kept: [], project: CARDS }), { status: 200 })
      }
      return new Response('{}', { status: 200 })
    })
    act(() => useStudio.getState().handleEvent({ type: 'effect', path: 'effects/x.html', version: 'v2' }))
    await new Promise((res) => setTimeout(res, EFFECT_COALESCE_MS + 30))
    expect(queryByText(en.preview.effectFailed('gone'))).toBeTruthy()
    release()
    await waitFor(() => expect(getByText(en.preview.effectFailed('gone'))).toBeTruthy())
  })
})

describe('fix round 2: what the frames share stays with the project', () => {
  const props = { mt: 'tok en', W: 1920, H: 1080, stageW: 960, fps: 30, rate: 0 }
  /** Mounts clipA on effects/x.html and lets its host freeze (it loaded, never answered a frame). */
  async function frozen(s = paged(['effects/x.html'])) {
    const r = await mount(layerOf(s, 10))
    vi.useFakeTimers()
    act(() => r.frame.dispatchEvent(new Event('load')))
    answer(r.frame, { type: 'ovs:host-ready' })
    act(() => vi.advanceTimersByTime(HOST_HANG_MS + 20))
    expect(r.container.querySelector('iframe')).toBeNull()
    expect(effectHostMemory().blamed).not.toBeNull()
    return { ...r, s }
  }
  const settleReads = async () => {
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10)
    })
  }

  it('a blame in one project never holds a same-named page in another, nor the same project opened again', async () => {
    const { container, rerender, s } = await frozen()
    act(() => useStudio.setState({ dir: 'C:/b' }))
    await settleReads()
    rerender({ layer: layerOf(s, 11) })
    expect(container.querySelector('iframe')).toBeTruthy()
    expect(effectHostMemory()).toEqual({ blamed: null, forms: [], retried: [] })
    cleanup()
    // Back in the first project, blamed again; closed and opened again: it runs.
    useStudio.setState({ dir: 'C:/p' })
    vi.useRealTimers()
    const again = await frozen()
    act(() => useStudio.setState({ dir: null }))
    act(() => useStudio.setState({ dir: 'C:/p' }))
    await settleReads()
    again.rerender({ layer: layerOf(again.s, 11) })
    expect(again.container.querySelector('iframe')).toBeTruthy()
  })

  it('turning off the culprit\'s effect leaves the other clips on the looping set down', async () => {
    const s = threeClips()
    const r = render(
      <>
        <EffectFrame {...props} layer={layerOf(s, 110)} key="a" />
        <EffectFrame {...props} layer={layerOf(s, 110, 'clipB')} key="b" />
      </>,
    )
    const [a0] = await waitFor(() => {
      const f = [...r.container.querySelectorAll('iframe')]
      expect(f).toHaveLength(2)
      return f
    })
    vi.useFakeTimers()
    act(() => a0!.dispatchEvent(new Event('load')))
    answer(a0!, { type: 'ovs:host-ready' })
    act(() => vi.advanceTimersByTime(HOST_HANG_MS + 20))
    expect(r.container.querySelectorAll('iframe')).toHaveLength(0)
    // clipA (the one that froze) turns its effect off; clipB still runs the looping page.
    const seqs = structuredClone(s.sequences)
    ;(seqs.get(s.currentSequence!)!.tracks[0]!.items[0] as any).effects[0].on = false
    act(() => useStudio.setState({ sequences: seqs }))
    const off = { ...s, sequences: seqs }
    r.rerender(
      <>
        <EffectFrame {...props} layer={layerOf(off, 110)} key="a" />
        <EffectFrame {...props} layer={layerOf(off, 110, 'clipB')} key="b" />
      </>,
    )
    await settleReads()
    expect(effectHostMemory().blamed).not.toBeNull()
    expect(r.container.querySelector('[data-testid="effect-clipB"]')).toBeNull()
    expect(r.getAllByText(en.preview.effectsUnavailable)).toHaveLength(1)
  })

  it('a failed read after a header change says so over the running host, and keeps saying it between tries', async () => {
    const { frame, container, getByText } = await mount(layerOf(paged(['effects/x.html']), 10))
    act(() => frame.dispatchEvent(new Event('load')))
    answer(frame, { type: 'ovs:host-ready' })
    answer(frame, { type: 'ovs:host-drawn', frame: 10, time: 0, picture: { w: 1, h: 1 } })
    // Each read takes a moment to fail, as a real one does: the time between tries shows.
    vi.stubGlobal('fetch', async (url: string) => {
      if (String(url) !== '/api/effects') return new Response('{}', { status: 200 })
      await new Promise((r) => setTimeout(r, 200))
      return new Response(JSON.stringify({ error: { code: 'Internal', message: 'disk said no' } }), { status: 500 })
    })
    act(() => useStudio.getState().handleEvent({ type: 'effect', path: 'effects/x.html', version: 'v2' }))
    await waitFor(() => expect(getByText(en.preview.effectsNotRead).getAttribute('title')).toContain('disk said no'))
    // The host that ran keeps running what it ran.
    expect(container.querySelector('iframe')).toBe(frame)
    // Across the next try (it fails too): never "loading" in between.
    const seen = new Set<string>()
    const t0 = Date.now()
    while (Date.now() - t0 < CARDS_RETRY_MS[0]! + 500) {
      // Every look: the one badge, saying the read failed.
      seen.add(JSON.stringify([...container.querySelectorAll('.mask-badge')].map((b) => b.textContent)))
      await new Promise((r) => setTimeout(r, 20))
    }
    expect(seen).toEqual(new Set([JSON.stringify([en.preview.effectsNotRead])]))
  })

  it('a host cleared of blame waits for the new headers, never the old page', async () => {
    const { container } = await frozen()
    let release!: () => void
    const held = new Promise<void>((r) => (release = r))
    vi.stubGlobal('fetch', async (url: string) => {
      if (String(url) === '/api/effects') {
        await held
        return new Response(JSON.stringify({ builtin: [], kept: [], project: CARDS }), { status: 200 })
      }
      return new Response('{}', { status: 200 })
    })
    // The page is written again: its set changes, the blame goes; the old page must not come back meanwhile.
    await changeEffect('effects/x.html', 'fixed')
    expect(container.querySelector('iframe')).toBeNull()
    release()
    await settleReads()
    const f = container.querySelector('iframe')!
    const posted: any[] = []
    vi.spyOn(f.contentWindow!, 'postMessage').mockImplementation(((d: unknown) => posted.push(d)) as any)
    act(() => f.dispatchEvent(new Event('load')))
    expect(posted[0].config.effects[0].url).toContain('&v=fixed')
  })

  it('page forms keep one version per page, and what clips that are gone left is dropped', async () => {
    const s = paged(['effects/x.html'])
    const page = { id: 'p', effect: 'effects/x.html' as const, on: true, settings: {} }
    const { frame } = await mount(layerOf(s, 10))
    act(() => frame.dispatchEvent(new Event('load')))
    answer(frame, { type: 'ovs:host-ready', forms: ['shader'] })
    expect(effectContexts([page], {})).toBe(1)
    // Version 2 of the page is free-form: the old version's form goes.
    act(() => useStudio.setState({ effectVersions: { 'effects/x.html': 'v2' } }))
    // The new host mounts once the effects are read again: under a full test run that can take past waitFor's second.
    await waitFor(() => expect(container2()).toBeTruthy(), { timeout: 5000 })
    const f2 = container2()!
    act(() => f2.dispatchEvent(new Event('load')))
    answer(f2, { type: 'ovs:host-ready', forms: ['free'] })
    expect(effectHostMemory().forms).toEqual(['effects/x.html'])
    expect(effectContexts([page], {})).toBe(2)
    expect(effectContexts([page], { 'effects/x.html': 'v2' })).toBe(2)
    // The clip goes from the project: its page's form goes with it.
    const seqs = structuredClone(s.sequences)
    seqs.get(s.currentSequence!)!.tracks[0]!.items = []
    act(() => useStudio.setState({ sequences: seqs }))
    expect(effectHostMemory().forms).toEqual([])
    function container2() {
      const f = document.querySelector('iframe')
      return f && f !== frame ? f : null
    }
  })

  it('a fresh try is kept per clip and dropped when the clip goes', async () => {
    const s = paged(['effects/x.html'])
    const { frame, container } = await mount(layerOf(s, 10))
    vi.useFakeTimers()
    act(() => frame.dispatchEvent(new Event('load')))
    answer(frame, { type: 'ovs:host-ready' })
    answer(frame, { type: 'ovs:host-error', effect: null, message: 'no WebGL' })
    act(() => vi.advanceTimersByTime(HOST_RETRY_MS + 10))
    expect(container.querySelector('iframe')).not.toBe(frame)
    expect(effectHostMemory().retried).toEqual(['clipA'])
    const seqs = structuredClone(s.sequences)
    seqs.get(s.currentSequence!)!.tracks[0]!.items = []
    act(() => useStudio.setState({ sequences: seqs }))
    expect(effectHostMemory().retried).toEqual([])
  })

  it('hidden, then shown again: what the host still owes starts its clock again', async () => {
    const { frame, container } = await mount(layerOf(paged(['effects/x.html']), 10))
    vi.useFakeTimers()
    act(() => frame.dispatchEvent(new Event('load')))
    answer(frame, { type: 'ovs:host-ready' }) // then it is sent frame 10 and never answers
    let state = 'hidden'
    const vis = vi.spyOn(document, 'visibilityState', 'get').mockImplementation(() => state as DocumentVisibilityState)
    act(() => document.dispatchEvent(new Event('visibilitychange')))
    act(() => vi.advanceTimersByTime(HOST_HANG_MS * 2))
    expect(container.querySelector('iframe')).toBe(frame)
    state = 'visible'
    act(() => document.dispatchEvent(new Event('visibilitychange')))
    act(() => vi.advanceTimersByTime(HOST_HANG_MS + 10))
    expect(container.querySelector('iframe')).toBeNull()
    vis.mockRestore()
  })
})

describe('effect versions in the store', () => {
  it('a burst from one project never lands in the next, and hidden names are no effect', async () => {
    vi.useFakeTimers()
    const h = useStudio.getState().handleEvent
    h({ type: 'effect', path: 'effects/.cache/x.html', version: 'h' })
    h({ type: 'effect', path: 'effects/.x.html', version: 'h' })
    vi.advanceTimersByTime(EFFECT_COALESCE_MS)
    expect(useStudio.getState().effectVersions).toEqual({})
    h({ type: 'effect', path: 'effects/x.html', version: 'p1' })
    useStudio.setState({ dir: 'C:/other' })
    vi.advanceTimersByTime(EFFECT_COALESCE_MS)
    expect(useStudio.getState().effectVersions).toEqual({})
  })

  it('coalesces the files of one effect into one version change', async () => {
    vi.useFakeTimers()
    const seen: Record<string, string>[] = []
    const off = useStudio.subscribe((s, p) => {
      if (s.effectVersions !== p.effectVersions) seen.push(s.effectVersions)
    })
    const h = useStudio.getState().handleEvent
    h({ type: 'effect', path: 'effects/glow/index.html', version: 'a' })
    h({ type: 'effect', path: 'effects/glow/main.js', version: 'b' })
    h({ type: 'effect', path: 'effects/glow/style.css', version: 'c' })
    h({ type: 'effect', path: 'effects/x.html', version: 'x1' })
    h({ type: 'effect', path: 'scenes/nope.html', version: 'n' })
    vi.advanceTimersByTime(EFFECT_COALESCE_MS)
    off()
    expect(seen).toEqual([{ 'effects/glow': 'c', 'effects/x.html': 'x1' }])
  })
})

describe('the context budget', () => {
  it('free-form pages count toward the WebGL context budget', () => {
    // Each host holds a context, each free-form page may hold one more; one that does not fit is left out.
    // Chrome keeps about 16 contexts alive in the one process they share: the budget stays under it.
    expect(MAX_EFFECT_CONTEXTS).toBe(12)
    const cost: Record<string, number> = { a: 10, b: 4, c: 1, d: 1, e: 9 }
    expect(pickEffectHosts(['a'], ['b', 'c', 'd'], (id) => cost[id]!)).toEqual(['a', 'c', 'd'])
    // The first on screen always mounts, even alone past the budget.
    expect(pickEffectHosts(['e', 'a'], ['c'], (id) => cost[id]! + 5)).toEqual(['e'])
    // A page not known yet counts as free-form; the forms the host reports make it exact.
    const page = (effect: `effects/${string}`) => ({ id: effect, effect, on: true, settings: {} })
    expect(effectContexts([page('effects/x.html'), page('effects/물결')], {})).toBe(3)
  })

  it('the forms a host reports make the count exact', async () => {
    const pages = [{ id: 'a', effect: 'effects/x.html' as const, on: true, settings: {} }, { id: 'b', effect: 'effects/물결' as const, on: true, settings: {} }]
    const { frame } = await mount(layerOf(paged(['effects/x.html', 'effects/물결']), 10))
    act(() => frame.dispatchEvent(new Event('load')))
    answer(frame, { type: 'ovs:host-ready', forms: ['shader', 'free'] })
    expect(effectContexts(pages, {})).toBe(2)
  })

  it('pickEffectHosts: on screen first, then standby, at most six', () => {
    expect(MAX_EFFECT_HOSTS).toBe(6)
    expect(pickEffectHosts(['a', 'b'], ['c', 'a', 'd', 'e', 'f', 'g', 'h'])).toEqual(['a', 'b', 'c', 'd', 'e', 'f'])
    expect(pickEffectHosts(['a', 'b', 'c', 'd', 'e', 'f', 'g'], ['h'])).toEqual(['a', 'b', 'c', 'd', 'e', 'f'])
  })

  it('effect_hosts_stay_within_budget', async () => {
    // Ten effect clips one second apart on one track; the playhead moved across all of them.
    const f = buildFixture()
    const seq = structuredClone(f.sequences.get(f.seqId)!)
    seq.tracks = [
      {
        ...seq.tracks[0]!,
        items: Array.from({ length: 10 }, (_, i) => ({
          id: `c${i}`, type: 'clip', start: i * 30, version: 1, asset: 'a', in: 0, out: 30, volumeDb: 0,
          transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 },
          effects: [{ id: 'fx', effect: 'effects/x.html', on: true, settings: {} }],
        })) as any,
      },
    ]
    useStudio.setState({ project: f.project, sequences: new Map([[seq.id, seq]]), currentSequence: seq.id, playhead: 0, comments: [], selection: [] })
    const { container } = render(<Preview />)
    const hosts = () => [...container.querySelectorAll('iframe')].filter((x) => x.getAttribute('src')?.includes('/media/effect-host?'))
    await waitFor(() => expect(hosts().length).toBeGreaterThan(0))
    let most = 0
    for (let p = 0; p < 300; p += 7) {
      act(() => useStudio.getState().setPlayhead(p))
      const under = `c${Math.floor(p / 30)}`
      await waitFor(() => expect(container.querySelector(`[data-testid="effect-${under}"] iframe`)).toBeTruthy())
      most = Math.max(most, hosts().length)
      expect(hosts().length).toBeLessThanOrEqual(MAX_EFFECT_HOSTS)
      // The one under the playhead is on screen, not on standby.
      expect((container.querySelector(`[data-testid="effect-${under}"]`) as HTMLElement).dataset.standby).toBeUndefined()
    }
    expect(most).toBe(MAX_EFFECT_HOSTS)
  })
})

describe('fix round 2: the budget says what it leaves out', () => {
  it('a clip on screen left out for the WebGL budget says so', async () => {
    const f = buildFixture()
    const seq = structuredClone(f.sequences.get(f.seqId)!)
    seq.tracks = Array.from({ length: 7 }, (_, i) => ({
      id: `t${i}`, kind: 'video', name: `V${i}`, muted: false,
      items: [{ id: `c${i}`, type: 'clip', start: 0, version: 1, asset: 'a', in: 0, out: 30, volumeDb: 0, transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }, effects: [{ id: 'fx', effect: 'effects/x.html', on: true, settings: {} }] }],
    })) as any
    useStudio.setState({ project: f.project, sequences: new Map([[seq.id, seq]]), currentSequence: seq.id, playhead: 5, comments: [], selection: [] })
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelectorAll('iframe')).toHaveLength(MAX_EFFECT_HOSTS))
    const list = container.querySelector('.effect-badges')!
    await waitFor(() => expect([...list.querySelectorAll('.mask-badge')].map((b) => b.textContent)).toContain(en.preview.effectsOverBudget))
    expect([...list.querySelectorAll('.mask-badge')].filter((b) => b.textContent === en.preview.effectsOverBudget)).toHaveLength(1)
  })
})

describe('words', () => {
  it('the effect frame has its words in English and Korean', () => {
    expect(en.preview.loadingEffect).toBeTruthy()
    expect(ko.preview.loadingEffect).toBeTruthy()
    expect(ko.preview.loadingEffect).not.toBe(en.preview.loadingEffect)
    expect(en.preview.effectFailed('Glow')).toContain('Glow')
    expect(ko.preview.effectFailed('글로우')).toContain('글로우')
    expect(ko.preview.effectsUnavailable).not.toBe(en.preview.effectsUnavailable)
    expect(ko.preview.effectHung).not.toBe(en.preview.effectHung)
    expect(ko.preview.effectsOverBudget).not.toBe(en.preview.effectsOverBudget)
  })
})
