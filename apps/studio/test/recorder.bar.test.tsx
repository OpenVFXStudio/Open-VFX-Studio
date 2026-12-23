// The recording bar: each mode (asking, countdown, recording, paused, saving, failed) in English and Korean.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { RecorderBar, type BarClient } from '../src/recorder/RecorderBar'
import type { BarState } from '../src/recorder/client'
import type { RecordingView } from '../src/recorder/bridge'
import { useStudio } from '../src/store'

afterEach(() => {
  cleanup()
  useStudio.setState({ lang: 'en' })
})

const view = (over: Partial<RecordingView> = {}): RecordingView => ({
  id: 'r1',
  phase: 'asking',
  by: { kind: 'agent', name: 'Claude Code' },
  note: 'The export demo',
  sources: { screen: { id: 'window:7:0', name: 'Notes' }, systemSound: true, webcam: { id: 'cam1', name: 'HD Webcam' }, mic: { id: 'mic1', name: 'USB Mic' } },
  timeline: true,
  sequence: 'seq1',
  dir: 'media/recordings/2026-12-09_10-00-00',
  askedAt: 1_000,
  startedAt: null,
  reason: null,
  error: null,
  utcOffsetMin: 540,
  result: null,
  elapsedMs: 0,
  at: 1_000,
  ...over,
})

function client(state: BarState, over: Partial<BarClient> = {}): BarClient {
  return {
    getState: () => state,
    subscribe: () => () => undefined,
    allow: vi.fn(async () => undefined),
    dontAllow: vi.fn(async () => undefined),
    pause: vi.fn(async () => undefined),
    resume: vi.fn(async () => undefined),
    stop: vi.fn(async () => undefined),
    close: vi.fn(),
    micLevel: () => 0.4,
    elapsedMs: () => 65_000,
    ...over,
  }
}

const bar = () => screen.getByRole('region')
const now = () => 1_000 + 15_000 // 15 s after the ask: 1:45 left

describe('RecorderBar', () => {
  it('asking: who, what, the note, the time left, Allow / Don’t allow (en)', () => {
    const c = client({ mode: 'asking', view: view() })
    render(<RecorderBar client={c} now={now} />)
    const t = bar().textContent!
    expect(t).toContain('Claude Code wants to record')
    expect(t).toContain('Notes')
    expect(t).toContain('Computer sound')
    expect(t).toContain('Webcam: HD Webcam')
    expect(t).toContain('Mic: USB Mic')
    expect(t).toContain('The export demo')
    expect(t).toContain('1:45')
    fireEvent.click(screen.getByRole('button', { name: 'Allow' }))
    expect(c.allow).toHaveBeenCalled()
    fireEvent.click(screen.getByRole('button', { name: 'Deny' }))
    expect(c.dontAllow).toHaveBeenCalled()
  })

  it('asking (ko): 해요체, the agent name untranslated', () => {
    useStudio.setState({ lang: 'ko' })
    render(<RecorderBar client={client({ mode: 'asking', view: view() })} now={now} />)
    const t = bar().textContent!
    expect(t).toContain('에이전트(Claude Code)가 녹화하려고 해요')
    expect(t).toContain('컴퓨터 소리')
    expect(t).toContain('웹캠: HD Webcam')
    expect(t).toContain('마이크: USB Mic')
    expect(screen.getByRole('button', { name: '허용' })).toBeTruthy()
    expect(screen.getByRole('button', { name: '거부' })).toBeTruthy()
  })

  it('countdown: the number and a way to stop', () => {
    const c = client({ mode: 'countdown', view: view({ phase: 'countdown' }), n: 2 })
    render(<RecorderBar client={c} now={now} />)
    expect(bar().textContent).toContain('2')
    fireEvent.click(screen.getByRole('button', { name: 'Stop' }))
    expect(c.stop).toHaveBeenCalled()
  })

  it('recording: timer, mic level, Pause, Stop, who started it', () => {
    const c = client({ mode: 'recording', view: view({ phase: 'recording' }), paused: false, ended: [], diskFull: false })
    render(<RecorderBar client={c} now={now} />)
    const t = bar().textContent!
    expect(t).toContain('01:05')
    expect(t).toContain('Started by Claude Code')
    expect(screen.getByRole('meter', { name: 'Mic level' })).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Pause' }))
    expect(c.pause).toHaveBeenCalled()
    fireEvent.click(screen.getByRole('button', { name: 'Stop' }))
    expect(c.stop).toHaveBeenCalled()
  })

  it('recording by the user: started by you, no meter without a mic', () => {
    const v = view({ phase: 'recording', by: { kind: 'human', name: 'user' }, sources: { screen: { id: 's', name: 'Screen 1' }, systemSound: false, webcam: null, mic: null } })
    render(<RecorderBar client={client({ mode: 'recording', view: v, paused: false, ended: [], diskFull: false })} now={now} />)
    expect(bar().textContent).toContain('Started by you')
    expect(screen.queryByRole('meter')).toBeNull()
  })

  it('paused (ko): Resume, and a source that ended says so', () => {
    useStudio.setState({ lang: 'ko' })
    const c = client({ mode: 'recording', view: view({ phase: 'paused' }), paused: true, ended: ['webcam'], diskFull: false })
    render(<RecorderBar client={c} now={now} />)
    const t = bar().textContent!
    expect(t).toContain('일시정지됨')
    expect(t).toContain('웹캠')
    fireEvent.click(screen.getByRole('button', { name: '계속' }))
    expect(c.resume).toHaveBeenCalled()
    expect(screen.getByRole('button', { name: '정지' })).toBeTruthy()
  })

  it('saving', () => {
    render(<RecorderBar client={client({ mode: 'saving', view: view({ phase: 'saving' }), diskFull: false })} now={now} />)
    expect(bar().textContent).toContain('Saving…')
    cleanup()
    useStudio.setState({ lang: 'ko' })
    render(<RecorderBar client={client({ mode: 'saving', view: view({ phase: 'saving' }), diskFull: true })} now={now} />)
    expect(bar().textContent).toContain('저장 중…')
    expect(bar().textContent).toContain('디스크')
  })

  it('failed: the message in the user’s language, and Close', () => {
    const c = client({ mode: 'failed', error: { code: 'NoPermission', device: 'camera', message: 'x' } })
    render(<RecorderBar client={c} now={now} />)
    expect(bar().textContent).toContain('Settings › Privacy & security › Camera')
    fireEvent.click(screen.getByRole('button', { name: 'Close' }))
    expect(c.close).toHaveBeenCalled()
    cleanup()
    useStudio.setState({ lang: 'ko' })
    render(<RecorderBar client={client({ mode: 'failed', error: { code: 'NoPermission', device: 'mic', message: 'x' } })} now={now} />)
    expect(bar().textContent).toContain('개인 정보 및 보안 › 마이크')
    expect(screen.getByRole('button', { name: '닫기' })).toBeTruthy()
  })

  it('failed because the Mac keeps the screen from OVS: where to allow it', () => {
    render(<RecorderBar client={client({ mode: 'failed', error: { code: 'NoPermission', device: 'screen', message: 'x' } })} now={now} />)
    expect(bar().textContent).toContain('Screen & System Audio Recording')
  })

  it('failed after a core restart, and nothing recorded', () => {
    render(<RecorderBar client={client({ mode: 'failed', error: { code: 'CoreRestarted', message: 'x' } })} now={now} />)
    expect(bar().textContent).toContain('OVS restarted. What was recorded is kept.')
    cleanup()
    render(<RecorderBar client={client({ mode: 'failed', error: { code: 'NothingRecorded', message: 'x' } })} now={now} />)
    expect(bar().textContent).toContain('Nothing was recorded.')
  })

  it('the page’s own failures in words (en), not their code', () => {
    for (const [code, words] of [
      ['NoScreen', 'The screen or window could not be recorded'],
      ['NothingToRecord', 'Nothing was chosen to record'],
      ['ENOSPC', 'The disk is full'],
      ['EPERM', 'could not write to the project folder'],
    ] as const) {
      render(<RecorderBar client={client({ mode: 'failed', error: { code, message: 'x' } })} now={now} />)
      expect(bar().textContent).toContain(words)
      cleanup()
    }
  })

  it('Allow and Don’t allow are off while the answer is on its way; ko says who started a user’s recording', () => {
    render(<RecorderBar client={client({ mode: 'asking', view: view(), answering: true })} now={now} />)
    expect((screen.getByRole('button', { name: 'Allow' }) as HTMLButtonElement).disabled).toBe(true)
    expect((screen.getByRole('button', { name: 'Deny' }) as HTMLButtonElement).disabled).toBe(true)
    cleanup()
    useStudio.setState({ lang: 'ko' })
    const v = view({ phase: 'recording', by: { kind: 'human', name: 'user' } })
    render(<RecorderBar client={client({ mode: 'recording', view: v, paused: false, ended: [], diskFull: false })} now={now} />)
    expect(bar().textContent).toContain('내가 시작했어요')
  })

  it('hidden renders nothing', () => {
    const { container } = render(<RecorderBar client={client({ mode: 'hidden' })} now={now} />)
    expect(container.textContent).toBe('')
  })

  it('no mode shows a missing string in Korean', () => {
    useStudio.setState({ lang: 'ko' })
    const states: BarState[] = [
      { mode: 'asking', view: view() },
      { mode: 'countdown', view: view(), n: 3 },
      { mode: 'recording', view: view({ phase: 'recording' }), paused: false, ended: ['mic', 'screen', 'systemSound'], diskFull: true },
      { mode: 'saving', view: view(), diskFull: true },
      { mode: 'failed', error: { code: 'CoreRestarted', message: 'x' } },
      { mode: 'failed', error: { code: 'NoCodec', message: 'x' } },
      { mode: 'failed', error: { code: 'RecorderLost', message: 'x' } },
      { mode: 'failed', error: { code: 'NoScreen', message: 'x' } },
      { mode: 'failed', error: { code: 'ScreenBusy', message: 'x' } },
      { mode: 'failed', error: { code: 'NoSource', message: 'x' } },
      { mode: 'failed', error: { code: 'NothingToRecord', message: 'x' } },
      { mode: 'failed', error: { code: 'Busy', message: 'x' } },
      { mode: 'failed', error: { code: 'NoProject', message: 'x' } },
      { mode: 'failed', error: { code: 'ENOSPC', message: 'x' } },
      { mode: 'failed', error: { code: 'EPERM', message: 'x' } },
      { mode: 'failed', error: { code: 'DiskFull', message: 'x' } },
      { mode: 'failed', error: { code: 'NoDevice', device: 'camera', message: 'x' } },
      { mode: 'failed', error: { code: 'DeviceBusy', device: 'mic', message: 'x' } },
      { mode: 'failed', error: { code: 'NoSystemSound', message: 'x' } },
    ]
    for (const s of states) {
      render(<RecorderBar client={client(s)} now={now} />)
      const t = bar().textContent!
      expect(t).not.toMatch(/undefined|\[object/)
      expect(t).toMatch(/[가-힣]/)
      cleanup()
    }
  })
})
