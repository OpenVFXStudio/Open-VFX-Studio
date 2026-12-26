// After an install of a model nobody ran on this kind of PC: whether to test it, and what to do when it did not work.
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { FirstTry } from '../src/panels/FirstTry'
import { useStudio, type Job } from '../src/store'

let calls: string[]
const askAgent = vi.fn()
const job = (id: string, kind: string, state: string, more: Partial<Job> = {}): Job =>
  ({ id, kind, label: `Install Voice (5 GB)`, state, progress: 1, log: [], error: null, subject: 'Voice', result: null, ...more }) as unknown as Job
const installed = job('i1', 'install-model', 'done', { result: { model: 'ovs.voice', installed: true, canTry: true } })
const say = (...jobs: Job[]) => act(() => useStudio.setState({ jobs }))
const text = () => screen.queryByRole('region')?.textContent ?? ''
beforeEach(() => {
  calls = []
  askAgent.mockClear()
  vi.stubGlobal('fetch', async (url: string) => {
    calls.push(String(url))
    return new Response(JSON.stringify(job('t1', 'try-model', 'queued')), { status: 200 })
  })
  useStudio.setState({ lang: 'en', jobs: [], askAgent })
  render(<FirstTry />)
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

it('asks once the install is done, and only for one that can be tested', () => {
  say(job('i0', 'install-model', 'running'))
  expect(text()).toBe('')
  say(job('i0', 'install-model', 'done', { result: { model: 'ovs.voice', installed: true } }))
  expect(text()).toBe('')
  say(installed)
  expect(text()).toContain('Voice is installed. Test it on this PC?')
  fireEvent.click(screen.getByRole('button', { name: 'Not now' }))
  expect(text()).toBe('')
})

it('tests it, and a test that worked leaves nothing', async () => {
  say(installed)
  fireEvent.click(screen.getByRole('button', { name: 'Test' }))
  await waitFor(() => expect(calls).toEqual(['/api/models/ovs.voice/try']))
  await waitFor(() => expect(text()).toBe(''))
  say(installed, job('t1', 'try-model', 'done', { result: { model: 'ovs.voice', works: true } }))
  expect(text()).toBe('')
})

it('one that did not work goes to the agent with what went wrong', () => {
  say(installed, job('t1', 'try-model', 'failed', { error: 'no kernel image' }))
  expect(text()).toContain('Voice did not work on this PC.')
  fireEvent.click(screen.getByRole('button', { name: 'Fix with agent' }))
  expect(askAgent.mock.calls[0]![0]).toMatch(/Voice.*no kernel image/s)
  expect(text()).toBe('')
})

it('one that has made something, was stopped or was removed is not asked about', () => {
  say(installed, job('g1', 'generate', 'done', { label: 'Voice: Hello', subject: 'Hello' }))
  expect(text()).toBe('')
  say(installed, job('t1', 'try-model', 'cancelled'))
  expect(text()).toBe('')
})
