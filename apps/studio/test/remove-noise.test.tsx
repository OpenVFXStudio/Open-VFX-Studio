// "Remove noise" in the Sound tab's Noise section (sound/RemoveNoise.tsx): a model's tool, from none installed to a cleaned
// clip with an amount.
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import type { ClipItem, ClipSound, Op, Sequence } from '@ovs/project'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { api } from '../src/api'
import { knownCause } from '../src/errors'
import { en } from '../src/i18n/en'
import { forgetModels, useNeeds } from '../src/needs/state'
import { clipSoundRequest } from '../src/preview/player'
import { resetSpeedMedia } from '../src/preview/Preview'
import { NoiseSection } from '../src/sound/NoiseSection'
import type { NoiseStatus } from '../src/sound/noise'
import { useStudio, type Job } from '../src/store'
import { buildFixture } from './fixtures'

const MODEL = { id: 'quiet', name: 'Quiet', oneVoice: true }
let status: NoiseStatus
let sent: Op[][]
let posted: [string, unknown][]
let seq: Sequence

const clip = (id: string, start: number, sound?: ClipSound): ClipItem => ({ id, type: 'clip', start, version: 3, asset: 'm', in: 0, out: 30, volumeDb: 0, transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }, ...(sound ? { sound } : {}) })
function show(sound?: ClipSound): void {
  const fx = buildFixture()
  const a = Object.values(fx.project.assets)[0]!
  const project = { ...fx.project, assets: { m: { ...a, id: 'm', path: 'C:\\Users\\me\\Videos\\말 one.wav', kind: 'audio' as const, hasAudio: true } } }
  seq = { ...fx.sequences.get(fx.seqId)!, tracks: [{ id: 'A', kind: 'audio', name: 'A', muted: false, items: [clip('x', 0, sound), clip('y', 30)] }] }
  useStudio.setState({ project, sequences: new Map([[seq.id, seq]]), currentSequence: seq.id, selection: ['x'], jobs: [], applyLocal: vi.fn(async (ops: Op[]) => void sent.push(ops)) })
}
const job = (patch: Partial<Job>): Job => ({ id: 'j1', kind: 'clean-sound', label: 'Remove noise', subject: '말 one.wav', state: 'running', progress: 0.42, etaSec: null, error: null, result: null, log: [], ...patch })
const press = (name: string) => fireEvent.click(screen.getByRole('button', { name }))
const want = { sequence: '', items: ['x'], actor: { kind: 'human', name: 'user' } }

beforeEach(() => {
  status = { unsteady: null, model: MODEL, cleaned: { everyone: false, oneVoice: false }, older: false, seconds: { everyone: null, oneVoice: null } }
  sent = []
  posted = []
  forgetModels()
  vi.spyOn(api, 'get').mockImplementation(async (url: string) => (url.startsWith('/api/noise?') ? status : url === '/api/models' ? { models: status.model ? [{ ...MODEL, installed: true, capabilities: ['clean-sound'] }] : [] } : { state: 'making', job: 's' }) as never)
  vi.spyOn(api, 'post').mockImplementation(async (url: string, body?: unknown) => void posted.push([url, body]) as never)
})
afterEach(() => {
  cleanup()
  resetSpeedMedia()
  vi.restoreAllMocks()
})

it('without a model it says so, and a press opens the card of what is needed', async () => {
  status = { ...status, model: null }
  show()
  render(<NoiseSection />)
  await screen.findByText('Needs model')
  expect(screen.queryByRole('radiogroup')).toBeNull()
  press('Remove noise')
  expect(posted).toEqual([])
  expect(useNeeds.getState().need).toEqual({ tool: 'Remove noise', job: 'clean-sound' })
})

it('starts the work with the voices picked, and shows the time only when it was measured here', async () => {
  show()
  render(<NoiseSection />)
  await screen.findByRole('button', { name: 'Remove noise' })
  expect(screen.queryByText(/^about/)).toBeNull()
  expect(screen.queryByText('Needs model')).toBeNull()
  cleanup()
  status = { ...status, seconds: { everyone: 41, oneVoice: 52 } }
  render(<NoiseSection />)
  await screen.findByText('about 41 s')
  fireEvent.click(screen.getByRole('radio', { name: 'Main voice' }))
  await screen.findByText('about 52 s')
  expect(sent).toEqual([])
  press('Remove noise')
  expect(posted).toEqual([['/api/noise', { ...want, sequence: seq.id, amount: 1, oneVoice: true }]])
})

it('shows how far the work is, stops it, and asks again when it ended', async () => {
  show()
  render(<NoiseSection />)
  await screen.findByRole('button', { name: 'Remove noise' })
  act(() => useStudio.setState({ jobs: [job({})] }))
  expect(screen.getByRole('progressbar').getAttribute('value')).toBe('0.42')
  expect(screen.getByText('42%')).toBeTruthy()
  expect(screen.queryByRole('button', { name: 'Remove noise' })).toBeNull()
  press('Cancel')
  expect(posted[0]![0]).toBe('/api/jobs/j1/cancel')

  status = { ...status, cleaned: { everyone: true, oneVoice: false } }
  const x = clip('x', 0, { clean: 1 })
  const was = clipSoundRequest(useStudio.getState().project!, seq, x)!.version
  const asked = vi.mocked(api.get).mock.calls.length
  act(() => useStudio.setState({ jobs: [job({ state: 'done', progress: 1 })] }))
  await waitFor(() => expect(vi.mocked(api.get).mock.calls.length).toBeGreaterThan(asked))
  // The preview asks for the clip's sound again too: what it is made of has changed.
  expect(clipSoundRequest(useStudio.getState().project!, seq, x)!.version).not.toBe(was)
})

it('a cleaned clip has an amount; another choice changes it at once only when that is cleaned too', async () => {
  status = { ...status, cleaned: { everyone: true, oneVoice: false } }
  show({ clean: 0.8 })
  render(<NoiseSection />)
  await screen.findByRole('radio', { name: 'Every voice' })
  const slider = screen.getByRole('slider', { name: 'Remove noise' }) as HTMLInputElement
  expect(slider.value).toBe('80')
  expect(screen.queryByRole('button', { name: 'Remove noise' })).toBeNull()
  fireEvent.click(screen.getByRole('radio', { name: 'Main voice' }))
  expect(sent).toEqual([])
  press('Remove noise')
  expect(posted.at(-1)![1]).toMatchObject({ amount: 0.8, oneVoice: true })
  press('Reset')
  expect(sent.at(-1)![0]).toMatchObject({ patch: { sound: { clean: 0, oneVoice: null } } })
  press('Apply to track')
  expect(posted.at(-1)![1]).toMatchObject({ items: ['y'], amount: 0.8, oneVoice: false })
  cleanup()
  status = { ...status, cleaned: { everyone: true, oneVoice: true } }
  render(<NoiseSection />)
  fireEvent.click(await screen.findByRole('radio', { name: 'Main voice' }))
  expect(sent.at(-1)![0]).toMatchObject({ patch: { sound: { oneVoice: true } } })
})

it('says when part of the clip is not cleaned, and offers another model what the last one did', async () => {
  show({ clean: 1 })
  render(<NoiseSection />)
  await screen.findByText(/not cleaned yet/)
  press('Remove noise')
  expect(posted.at(-1)![1]).toMatchObject({ amount: 1, oneVoice: false })
  cleanup()
  status = { ...status, cleaned: { everyone: true, oneVoice: false }, older: true }
  render(<NoiseSection />)
  fireEvent.click(await screen.findByRole('button', { name: 'Redo' }))
  expect(posted.at(-1)![1]).toMatchObject({ again: true })
})

it('an export that a clip stops says what to do', () => {
  const said = knownCause('the noise is not removed yet from all of clip c1: do Remove noise again, or turn it off', en)
  expect(said).toMatch(/^A clip has a part that is not cleaned yet/)
})
