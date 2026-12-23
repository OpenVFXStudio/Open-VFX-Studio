// Notifications: the decisions (notify.ts): what a job counts as, whether it may be shown, mute and its end, the
// words, the taskbar.
import { describe, expect, it } from 'vitest'
import { ALWAYS_ON, allowed, groupOf, modelOf, muteOf, muted, noteText, parseNotify, taskbar, windowsOff, type Job, type NotifySettings } from '../src/notify.js'

const at = (s: string) => new Date(s)
const on = (over: Partial<NotifySettings> = {}): NotifySettings => ({ ...ALWAYS_ON, ...over })
const job = (over: Partial<Job>): Job => ({ id: 'j', kind: 'render', label: 'Render', state: 'running', progress: 0, createdAt: 1_797_940_000_000, ...over })

describe('settings', () => {
  it('everything is on at first, and what is kept is read back', () => {
    expect(parseNotify(null)).toEqual(ALWAYS_ON)
    expect(parseNotify('{junk')).toEqual(ALWAYS_ON)
    expect(parseNotify('{"sound":false,"made":"no","mute":{"from":5}}')).toEqual(on({ sound: false }))
    const s = on({ on: false, agent: false, mute: { from: 5, until: null } })
    expect(parseNotify(JSON.stringify(s))).toEqual(s)
  })
  it('a kind that is off, all off, muted, or OVS in front: nothing', () => {
    expect(allowed(on(), 'renders', 0, false)).toBe(true)
    expect(allowed(on(), 'renders', 0, true)).toBe(false)
    expect(allowed(on({ renders: false }), 'renders', 0, false)).toBe(false)
    expect(allowed(on({ renders: false }), 'made', 0, false)).toBe(true)
    expect(allowed(on({ on: false }), 'made', 0, false)).toBe(false)
    expect(allowed(on({ mute: { from: 0, until: 10 } }), 'made', 5, false)).toBe(false)
  })
})

describe('mute', () => {
  it('an hour, and until turned on', () => {
    const now = at('2026-12-22T10:00:00')
    expect(muteOf('hour', now)).toEqual({ from: now.getTime(), until: now.getTime() + 3_600_000 })
    expect(muteOf('always', now)).toEqual({ from: now.getTime(), until: null })
    expect(muteOf('off', now)).toBeNull()
  })
  it('until tomorrow morning is the next 8 o’clock after a night', () => {
    const until = (s: string) => new Date(muteOf('morning', at(s))!.until!)
    expect(until('2026-12-22T10:00:00')).toEqual(at('2026-12-23T08:00:00'))
    expect(until('2026-12-31T23:59:00')).toEqual(at('2027-01-01T08:00:00'))
    // Past midnight, the user's "tomorrow morning" is this one.
    expect(until('2026-12-23T01:30:00')).toEqual(at('2026-12-23T08:00:00'))
    expect(until('2026-12-23T07:00:00')).toEqual(at('2026-12-24T08:00:00'))
  })
  it('ends on time, also after a restart, and does not outlast a clock that was set back', () => {
    const from = at('2026-12-22T10:00:00').getTime()
    const m = { from, until: from + 3_600_000 }
    expect(muted(null, from)).toBe(false)
    expect(muted(m, from)).toBe(true)
    expect(muted(m, from + 3_599_999)).toBe(true)
    expect(muted(m, from + 3_600_000)).toBe(false)
    expect(muted(m, from - 5_000)).toBe(true) // the clock was put right by seconds
    expect(muted(m, from - 86_400_000)).toBe(false)
    expect(muted({ from, until: null }, from - 86_400_000)).toBe(true)
  })
})

describe('what a job is', () => {
  it('previews are nobody’s news', () => {
    for (const k of ['proxy', 'thumbs', 'waveform', 'speed-preview', 'vfx-preview', 'steady-preview', 'vfx-find']) expect(groupOf(k)).toBeNull()
    expect(groupOf('render')).toBe('renders')
    expect(groupOf('generate')).toBe('made')
    expect(groupOf('vfx-remove')).toBe('made')
    expect(groupOf('follow')).toBe('made')
    expect(groupOf('clean-sound')).toBe('made')
    expect(groupOf('vfx-upscale')).toBe('made')
    expect(groupOf('smooth')).toBe('made')
    expect(groupOf('smooth-own')).toBe('made')
    expect(groupOf('install-addon')).toBe('installs')
  })
  it('a generation is named by its model, never its prompt', () => {
    expect(modelOf(job({ kind: 'generate', label: 'FLUX.1: a red door: at night', subject: 'a red door: at night' }))).toBe('FLUX.1')
    expect(modelOf(job({ kind: 'generate', label: 'odd', subject: 'a red door' }))).toBeNull()
    expect(modelOf(job({ kind: 'pipeline', label: 'Pipeline: x', subject: 'x' }))).toBeNull()
  })
})

describe('the words', () => {
  it('a render: the file, its length and the time it took', () => {
    const n = { what: 'renderDone', name: '아주 긴 이름.mp4', seconds: 80, tookMs: 185_000 } as const
    expect(noteText(n, 'en')).toEqual({ title: 'Export done', body: '아주 긴 이름.mp4\n1:20 long · took 3 min' })
    expect(noteText(n, 'ko')).toEqual({ title: '내보내기 완료', body: '아주 긴 이름.mp4\n길이 1:20 · 3분 걸렸어요' })
  })
  it('a failure says why when it can be said plainly', () => {
    const f = (error: string) => noteText({ what: 'renderFailed', name: 'a.mp4', error }, 'en').body
    expect(f('write: There is not enough space on the disk. (os error 112)')).toBe('a.mp4\nThe disk is full.')
    expect(f('CUDA out of memory. Tried to allocate')).toBe('a.mp4\nThe graphics card ran out of memory.')
    expect(f('ffmpeg exited with 1: C:\\secret\\x')).toBe('a.mp4\nOpen OVS to see why.')
  })
  it('things made: one with its model, several as counts', () => {
    expect(noteText({ what: 'made', made: 1, failed: 0, models: ['FLUX.1'] }, 'en')).toEqual({ title: '1 made', body: 'FLUX.1' })
    expect(noteText({ what: 'made', made: 8, failed: 1, models: ['A', 'B', 'C'] }, 'en')).toEqual({ title: '8 made, 1 failed', body: 'A, B and 1 more' })
    expect(noteText({ what: 'made', made: 0, failed: 2, models: [] }, 'ko').title).toBe('2개 실패')
    expect(noteText({ what: 'made', made: 8, failed: 1, models: ['A', 'B', 'C'] }, 'ko')).toEqual({ title: '8개 완료, 1개 실패', body: 'A, B 외 1개' })
  })
  it('an agent that finished says what was made meanwhile', () => {
    expect(noteText({ what: 'agentDone', name: 'Claude', made: 8, failed: 1 }, 'en')).toEqual({ title: 'The agent finished', body: 'Claude\n8 made, 1 failed' })
    expect(noteText({ what: 'agentAsks', name: null }, 'ko')).toEqual({ title: '에이전트가 답을 기다려요', body: 'OVS에서 답해 주세요.' })
  })
})

describe('the taskbar', () => {
  it('shows the render, else the first work that runs; nothing for previews and waiting work', () => {
    expect(taskbar([], false)).toEqual({ value: -1, mode: 'none' })
    expect(taskbar([job({ kind: 'thumbs', progress: 0.5 }), job({ state: 'queued' })], false)).toEqual({ value: -1, mode: 'none' })
    expect(taskbar([job({ kind: 'generate', progress: 0.2 }), job({ progress: 0.5 })], false)).toEqual({ value: 0.5, mode: 'normal' })
    expect(taskbar([job({ kind: 'generate', progress: 0 })], false)).toEqual({ value: 2, mode: 'indeterminate' })
  })
  it('is red after a failure until new work runs', () => {
    expect(taskbar([], true)).toEqual({ value: 1, mode: 'error' })
    expect(taskbar([job({ progress: 0.5 })], true)).toEqual({ value: 0.5, mode: 'normal' })
  })
})

describe('Windows’ own switches', () => {
  it('are read from reg query', () => {
    expect(windowsOff('    ToastEnabled    REG_DWORD    0x0', '')).toBe(true)
    expect(windowsOff('    ToastEnabled    REG_DWORD    0x1', '    Enabled    REG_DWORD    0x0')).toBe(true)
    expect(windowsOff('    ToastEnabled    REG_DWORD    0x1', '')).toBe(false)
    expect(windowsOff('', '')).toBe(false)
  })
})
