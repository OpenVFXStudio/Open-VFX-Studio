// A failed job in the Jobs panel (src/panels/JobFailure.tsx): a sentence, not the program's log.
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { t } from '../src/i18n'
import { jobFailure } from '../src/panels/JobFailure'
import { JobsPanel } from '../src/panels/JobsPanel'
import { useStudio, type Job } from '../src/store'

const LOG = 'C:/Users/me/ffmpeg.exe exited with code -1: Stream #0:0 (png) -> fps:default\n[Parsed_scale2ref_33 @ 00000215b16902c0] scale2ref is deprecated, use scale=rw:rh instead'
const job = (kind: string, error: string | null): Job => ({ id: 'j1', kind, label: 'Render a.mp4', subject: 'a.mp4', state: 'failed', progress: 0.2, etaSec: null, error, result: null, log: [] }) as Job

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ jobs: [], lang: 'en', renderOpen: false })
})

it('says what failed and what to do; the log is behind Details, to scroll and to copy', async () => {
  const writeText = vi.fn(async () => {})
  vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText } })
  useStudio.setState({ jobs: [job('render', LOG)] })
  render(<JobsPanel />)
  const row = screen.getByTestId('job-row')
  expect(row.textContent).toContain('The export failed.')
  expect(row.textContent).not.toContain('scale2ref')
  expect(screen.getByRole('button', { name: 'Retry' })).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'Details' }))
  expect(row.querySelector('.technical')!.textContent).toBe(LOG)
  fireEvent.click(screen.getByRole('button', { name: 'Copy' }))
  await waitFor(() => expect(writeText).toHaveBeenCalledWith(LOG))
  expect(await screen.findByRole('button', { name: 'Copied' })).toBeTruthy()

  // A cause it knows is named, in the user's language; a sentence of the core's own stays; no reason at all still says so.
  const say = (kind: string, error: string | null, retry = kind === 'render') => jobFailure(job(kind, error), t(), retry).say
  expect(say('render', 'ffmpeg exited with code 1: No space left on device')).toBe('The export failed. The disk is full. Free some space.')
  expect(say('render', '[in#0] Error opening input: No such file or directory\nError opening input file C:/my clips/b.mov.\nError opening input files')).toContain('b.mov')
  expect(say('generate', 'torch.OutOfMemoryError: CUDA out of memory. Tried to allocate 2.00 GiB')).toContain('graphics card ran out of memory')
  expect(say('generate', 'The model has no voice called Anna.')).toBe('The model has no voice called Anna.')
  // The agent ended its run before the job it asked for was done.
  expect(say('steady', 'run rjpsdj28g has ended')).toBe('The agent had finished before this was ready, so your video stayed as it was. Ask the agent to do it again.')
  const elsewhere = 'npm could not install charts@1.0.0: the package "evil" is left out, and nothing was installed: it comes from git+https://example.invalid/evil.git, not from npm, and such a package can run programs on this computer while it is installed'
  expect(say('install-scene-package', elsewhere)).toContain('“evil” was left out and nothing was installed')
  expect(say('render', null)).toBe('The export failed.')
  // "Try again" is said where no Retry button stands beside it.
  expect(say('generate', 'CUDA out of memory')).toBe('The graphics card ran out of memory. Close other apps that use it, then try again.')
  expect(say('generate', 'CUDA out of memory', true)).toBe('The graphics card ran out of memory. Close other apps that use it.')
  expect(say('generate', null)).toBe('This job failed. Try again.')
  expect(say('generate', null, true)).toBe('This job failed.')
  useStudio.setState({ lang: 'ko' })
  expect(say('steady', 'run rjpsdj28g has ended')).toMatch(/^이 작업이 끝나기 전에/)
  expect(say('render', LOG)).toMatch(/^내보내지 못했어요\./)
  expect(say('install-scene-package', elsewhere)).toContain('“evil” 패키지는 빼 두었고')
})
