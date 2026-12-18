// The preview's effect frame (stage 3, Task 13): a clip with page effects plays through the core-served effect host in
// a sandboxed iframe. The host's window is jsdom's (it loads nothing): what the studio posts to it is captured, and
// its answers are posted to the studio's window with the iframe's window as their source.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, render, waitFor } from '@testing-library/react'
import { EffectFrame, HOST_HANG_MS, HOST_RESTART_MS, pickEffectHosts, resetEffectCards, MAX_EFFECT_HOSTS } from '../src/preview/EffectFrame'
import { Preview, resetSpeedMedia } from '../src/preview/Preview'
import { effectCrop, layersAt, placeStyle, SEEK_INTO_FRAME, type LayerSource, type PlayerLayer } from '../src/preview/player'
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
  vi.unstubAllGlobals()
  vi.useRealTimers()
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
  return { project: structuredClone(f.project), sequences: seqs, currentSequence: f.seqId }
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
/** The host answering the studio. */
const answer = (frame: HTMLIFrameElement, data: unknown) =>
  act(() => {
    window.dispatchEvent(new MessageEvent('message', { data, source: frame.contentWindow as Window }))
  })
const frames = (posted: any[]) => posted.filter((m) => m.type === 'ovs:host-frame')

describe('the effect frame', () => {
  it('posts_init_with_effect_urls_and_source', async () => {
    const s = paged(['effects/글리치 효과.html', 'effects/물결'])
    const { frame, posted } = await mount(layerOf(s, 10))
    expect(frame.getAttribute('sandbox')).toBe('allow-scripts')
    expect(frame.getAttribute('src')).toBe('/media/effect-host?mt=tok%20en')
    // W×H, drawn to fit the stage as scene frames are.
    expect(frame.style.width).toBe('1920px')
    expect(frame.style.transform).toBe('scale(0.5)')
    act(() => frame.dispatchEvent(new Event('load')))
    const init = posted.find((m) => m.type === 'ovs:host-init')
    const o = window.location.origin
    expect(init.config).toMatchObject({ w: 1920, h: 1080, fps: 30, input: 'video' })
    expect(init.config.effects).toEqual([
      { url: `${o}/media/__ovs__/tok%20en/effects/${encodeURIComponent('글리치 효과.html')}?effect=1`, specs: CARDS[0]!.settings },
      // A folder effect loads at its folder, with the slash, so its own files resolve inside it.
      { url: `${o}/media/__ovs__/tok%20en/effects/${encodeURIComponent('물결')}/?effect=1`, specs: [] },
    ])
    expect(init.source).toEqual({ url: `${o}/media/cache/proxies/a.mp4?mt=tok%20en` })
    // No colour block and no flash: no grade pass.
    expect(init.config.grade).toBeUndefined()
    cleanup()

    // A clip that grades: grade.frag goes along; each frame brings its uniforms.
    const g = paged(['effects/x.html'], (c) => (c.color = { exposure: 1 }))
    const graded = await mount(layerOf(g, 10))
    act(() => graded.frame.dispatchEvent(new Event('load')))
    const gi = graded.posted.find((m) => m.type === 'ovs:host-init')
    expect(gi.config.grade.frag).toContain('uWashAmount')
    answer(graded.frame, { type: 'ovs:host-ready' })
    expect(frames(graded.posted)[0].grade.uExposure).toBe(1)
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
    act(() => frame.dispatchEvent(new Event('load')))
    answer(frame, { type: 'ovs:host-ready' })
    const l = layerOf(s, 20) as Extract<PlayerLayer, { type: 'video' }>
    const [f0] = frames(posted)
    expect(f0.clock).toEqual({ seek: l.playSec + SEEK_INTO_FRAME, rate: 0.5, play: true })
    rerender({ layer: layerOf(s, 21), rate: 1 })
    const [, f1] = frames(posted)
    expect(f1).toMatchObject({ frame: 21, clock: { rate: 0.5, play: true } })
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
    // It stays down after the restart pause (the others come back).
    act(() => vi.advanceTimersByTime(HOST_RESTART_MS + 10))
    expect(container.querySelector('iframe')).toBeNull()
    expect(container.querySelector('[data-testid="effect-clipA"]')).toBeNull()
    // Once an effect page changes (the agent rewrote the one that never yields, here another clip's), a fresh host is tried.
    act(() => useStudio.getState().handleEvent({ type: 'effect', path: 'effects/other.html', version: 'fixed' }))
    act(() => vi.advanceTimersByTime(EFFECT_COALESCE_MS + 1))
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10)
    })
    expect(container.querySelector('iframe')).toBeTruthy()
    expect(container.querySelector('iframe')).not.toBe(frame)
  })

  it('a frozen host takes every host down at once; the others come back afresh after the pause', async () => {
    // They share the frozen process: Chrome ends it only once no frame is left in it.
    const s = paged(['effects/x.html'])
    const b = paged(['effects/물결'], undefined, 'clipB')
    const props = { mt: 'tok en', W: 1920, H: 1080, stageW: 960, fps: 30, rate: 0 }
    const r = render(
      <>
        <EffectFrame {...props} layer={layerOf(s, 10)} />
        <EffectFrame {...props} layer={layerOf(b, 110, 'clipB')} />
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
    // clipA's host never answered: both go.
    expect(r.container.querySelectorAll('iframe')).toHaveLength(0)
    act(() => vi.advanceTimersByTime(HOST_RESTART_MS + 10))
    const after = [...r.container.querySelectorAll('iframe')]
    expect(after).toHaveLength(1)
    expect(after[0]).not.toBe(b0)
    expect(r.container.querySelector('[data-testid="effect-clipB"] iframe')).toBe(after[0])
  })

  it('a host that never loads (put into a process another page froze) takes the hosts down too, and comes back', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true })
    const { container, queryByText } = await mount(layerOf(paged(['effects/x.html']), 10))
    const first = container.querySelector('iframe')
    expect(first).toBeTruthy()
    act(() => vi.advanceTimersByTime(HOST_HANG_MS + 10))
    expect(container.querySelector('iframe')).toBeNull()
    // Not blamed: it is not the frozen one, so it comes back after the pause.
    expect(queryByText(en.preview.effectsUnavailable)).toBeNull()
    act(() => vi.advanceTimersByTime(HOST_RESTART_MS + 10))
    expect(container.querySelector('iframe')).toBeTruthy()
    expect(container.querySelector('iframe')).not.toBe(first)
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

describe('effect versions in the store', () => {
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
    const hosts = () => [...container.querySelectorAll('iframe')].filter((x) => x.getAttribute('src')?.startsWith('/media/effect-host'))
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

describe('words', () => {
  it('the effect frame has its words in English and Korean', () => {
    expect(en.preview.loadingEffect).toBeTruthy()
    expect(ko.preview.loadingEffect).toBeTruthy()
    expect(ko.preview.loadingEffect).not.toBe(en.preview.loadingEffect)
    expect(en.preview.effectFailed('Glow')).toContain('Glow')
    expect(ko.preview.effectFailed('글로우')).toContain('글로우')
    expect(ko.preview.effectsUnavailable).not.toBe(en.preview.effectsUnavailable)
    expect(ko.preview.effectHung).not.toBe(en.preview.effectHung)
  })
})
