// What this PC is using (GPU, its memory, CPU, RAM): small meters in the title bar while a project is open, read from
// GET /api/system/usage every 2 s while the window is in sight.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, render, screen } from '@testing-library/react'
import { UsageMeters } from '../src/panels/UsageMeters'
import { useStudio } from '../src/store'

let usage: unknown
let reads = 0

beforeEach(() => {
  reads = 0
  usage = {
    cpu: { percent: 8.4 },
    ram: { usedGb: 21.3, totalGb: 63.9 },
    gpu: { name: 'NVIDIA GeForce RTX 5090', percent: 34, vramUsedGb: 29.5, vramTotalGb: 31.8 },
  }
  vi.useFakeTimers()
  vi.stubGlobal('fetch', async (url: string) => {
    if (String(url) === '/api/system/usage') {
      reads++
      return new Response(JSON.stringify(usage), { status: 200 })
    }
    return new Response('{}', { status: 200 })
  })
  useStudio.setState({ lang: 'en' })
})

afterEach(() => {
  cleanup()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

const settle = () => act(async () => void (await vi.advanceTimersByTimeAsync(0)))

describe('UsageMeters', () => {
  it('shows CPU, RAM, GPU and GPU memory as meters (in that order), the details on hover', async () => {
    render(<UsageMeters />)
    await settle()
    const meters = screen.getAllByRole('meter')
    expect(meters.map((x) => x.getAttribute('aria-label'))).toEqual(['CPU', 'RAM', 'GPU', 'GPU memory'])
    expect(meters.map((x) => x.getAttribute('aria-valuenow'))).toEqual(['8', '33', '34', '93'])
    expect(meters[2]!.getAttribute('title')).toBe('GPU: NVIDIA GeForce RTX 5090, 34% busy')
    expect(meters[3]!.getAttribute('title')).toBe('GPU memory: 29.5 / 31.8\u00a0GB')
    expect(meters[1]!.getAttribute('title')).toBe('RAM: 21.3 / 63.9\u00a0GB')
    // Nearly full: the meter turns amber (a signal), the rest stay neutral.
    expect(meters[3]!.classList.contains('full')).toBe(true)
    expect(meters[2]!.classList.contains('full')).toBe(false)
  })

  it('a Mac’s GPU works in the RAM: how busy it is, and no meter for a memory it does not have', async () => {
    usage = { cpu: { percent: 22 }, ram: { usedGb: 11, totalGb: 32 }, gpu: { name: 'Apple M1 Pro', percent: 91 } }
    render(<UsageMeters />)
    await settle()
    const meters = screen.getAllByRole('meter')
    expect(meters.map((x) => x.getAttribute('aria-label'))).toEqual(['CPU', 'RAM', 'GPU'])
    expect(meters[2]!.getAttribute('aria-valuenow')).toBe('91')
    expect(meters[2]!.getAttribute('title')).toBe('GPU: Apple M1 Pro, 91% busy')
  })

  it('without a GPU it can read, it shows CPU and RAM only', async () => {
    usage = { cpu: { percent: 50 }, ram: { usedGb: 8, totalGb: 16 }, gpu: null }
    render(<UsageMeters />)
    await settle()
    expect(screen.getAllByRole('meter').map((x) => x.getAttribute('aria-label'))).toEqual(['CPU', 'RAM'])
  })

  it('reads again every 2 s, and not while the window is hidden', async () => {
    render(<UsageMeters />)
    await settle()
    expect(reads).toBe(1)
    await act(async () => void (await vi.advanceTimersByTimeAsync(2000)))
    expect(reads).toBe(2)
    Object.defineProperty(document, 'visibilityState', { value: 'hidden', configurable: true })
    await act(async () => void (await vi.advanceTimersByTimeAsync(6000)))
    expect(reads).toBe(2)
    Object.defineProperty(document, 'visibilityState', { value: 'visible', configurable: true })
    document.dispatchEvent(new Event('visibilitychange'))
    await settle()
    expect(reads).toBe(3)
  })

  it('says it in Korean', async () => {
    useStudio.setState({ lang: 'ko' })
    render(<UsageMeters />)
    await settle()
    expect(screen.getAllByRole('meter').map((x) => x.getAttribute('aria-label'))).toEqual(['CPU', 'RAM', 'GPU', 'GPU 메모리'])
    expect(screen.getAllByRole('meter')[2]!.getAttribute('title')).toBe('GPU: NVIDIA GeForce RTX 5090, 34% 사용 중')
  })
})
