// The notice that says by itself that an installed model has a newer version (panels/ModelUpdates.tsx).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { toSay, useModelUpdates, type ModelUpdate } from '../src/modelUpdates'
import { ModelUpdates } from '../src/panels/ModelUpdates'
import { useStudio, type Job } from '../src/store'

const music: ModelUpdate = { id: 'ace-music', name: 'ACE Music', version: 'aa', news: [{ date: '2026-12-30', text: 'Four times faster.', textKo: '4배 빨라요.' }] }
const voice: ModelUpdate = { id: 'voxcpm2', name: 'VoxCPM2', version: 'bb', news: [] }
const DAY = 24 * 3600_000

describe('a newer version of an installed model', () => {
  let there: ModelUpdate[]
  let asked: { url: string; body: unknown }[]
  let answer: () => Response
  const job = (over: Partial<Job> = {}) => ({ id: 'j1', kind: 'install-model', label: 'Install', subject: 'ACE Music', state: 'running', progress: 0, ...over }) as Job
  beforeEach(() => {
    vi.useFakeTimers({ now: new Date('2026-12-30T12:00:00Z') })
    localStorage.clear()
    there = [music]
    asked = []
    answer = () => Response.json(job())
    useStudio.setState({ jobs: [], lang: 'en', toast: null } as never)
    useModelUpdates.setState({ list: [], later: {} })
    vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
      if (init?.method === 'POST') {
        asked.push({ url: String(url), body: JSON.parse(String(init.body)) })
        return answer()
      }
      return Response.json(there)
    })
  })
  afterEach(() => {
    cleanup()
    vi.unstubAllGlobals()
    vi.useRealTimers()
  })
  const wait = (ms = 0) => act(() => vi.advanceTimersByTimeAsync(ms))
  const show = async () => {
    render(<ModelUpdates />)
    await wait()
  }
  const notice = () => screen.queryByRole('region', { name: 'Model updates' })

  it('is said with what it changes, and taken with one press', async () => {
    await show()
    expect(notice()!.textContent).toContain('There is a new version of ACE Music. Four times faster.')
    fireEvent.click(within(notice()!).getByRole('button', { name: 'Update' }))
    await wait()
    expect(asked).toEqual([{ url: '/api/models/ace-music/install', body: { update: true } }])
    expect(useStudio.getState().jobs).toHaveLength(1)
    // Its install says the rest.
    await wait(1000)
    expect(notice()?.isConnected ?? false).toBe(false)
  })

  it('is said in the words of the language shown', async () => {
    useStudio.setState({ lang: 'ko' })
    await show()
    expect(document.body.textContent).toContain('4배 빨라요.')
  })

  it('found while OVS runs it shows without a restart', async () => {
    there = []
    await show()
    expect(notice()).toBeNull()
    there = [music]
    await wait(60_000)
    expect(notice()).toBeTruthy()
  })

  it('put off it comes back in a week, its next version at once', async () => {
    await show()
    fireEvent.click(within(notice()!).getByRole('button', { name: 'Not now' }))
    await wait(1000)
    expect(notice()).toBeNull()
    const { later } = useModelUpdates.getState()
    expect(toSay([music], later, Date.now() + 6 * DAY)).toEqual([])
    expect(toSay([music], later, Date.now() + 8 * DAY)).toEqual([music])
    expect(toSay([{ ...music, version: 'cc' }], later, Date.now())).toHaveLength(1)
    // It is kept across restarts.
    expect(JSON.parse(localStorage.getItem('ovs.modelUpdates.later')!)['ace-music'].version).toBe('aa')
  })

  it('several are one notice, taken together or one by one', async () => {
    there = [music, voice]
    await show()
    expect(notice()!.textContent).toContain('2 models have a new version.')
    fireEvent.click(within(notice()!).getByRole('button', { name: 'Update all' }))
    await wait()
    expect(asked.map((a) => a.url)).toEqual(['/api/models/ace-music/install', '/api/models/voxcpm2/install'])
  })

  it('a refusal is said, and the notice stays', async () => {
    answer = () => Response.json({ error: { code: 'NoUpdate', message: 'x' } }, { status: 409 })
    await show()
    fireEvent.click(within(notice()!).getByRole('button', { name: 'Update' }))
    await wait()
    expect(useStudio.getState().toast).toBe('It is up to date.')
    expect(notice()).toBeTruthy()
  })
})
