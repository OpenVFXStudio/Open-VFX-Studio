// What this computer lacks, said in the user's language: no H.264 encoder (Windows N and KN), no ffmpeg (a source build).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { ApiError } from '../src/api'
import { plainError } from '../src/errors'
import { en } from '../src/i18n/en'
import { ko } from '../src/i18n/ko'
import { JobsPanel } from '../src/panels/JobsPanel'
import { RenderDialog } from '../src/panels/RenderDialog'
import { useStudio } from '../src/store'

const PAGE = 'https://support.microsoft.com/x'
const noEncoder = { code: 'NoEncoder', message: 'This computer has nothing that makes H.264 video …', url: PAGE }

beforeEach(() => {
  localStorage.clear()
  useStudio.setState({ lang: 'ko', jobs: [], hiddenRefusals: [], toast: null, dir: 'C:/V', project: { name: 'A', width: 1920, height: 1080, fps: 30 } as never })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ lang: 'en', jobs: [], toast: null })
})

describe('what this computer lacks', () => {
  it('ffmpeg: its own sentence; another missing tool keeps the words of the core', () => {
    const of = (message: string, m: typeof ko) => plainError(new ApiError(500, { code: 'MissingTool', message }), m)
    expect(of('ffprobe not found. The installed app …', ko)).toBe(ko.errors.code.MissingTool)
    expect(of('ffmpeg not found. The installed app …', en)).toBe(en.errors.code.MissingTool)
    expect(of('chrome not found: set OVS_CHROME', ko)).toBe('chrome not found: set OVS_CHROME')
  })

  it('no encoder: Render says so in Korean, and nothing goes to Jobs', async () => {
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ error: noEncoder }), { status: 409 }))
    const onClose = vi.fn()
    render(<RenderDialog onClose={onClose} />)
    fireEvent.click(screen.getByRole('button', { name: ko.renderDialog.render }))
    await waitFor(() => expect(JSON.stringify(useStudio.getState().toast)).toContain('Media Feature Pack'))
    expect(onClose).not.toHaveBeenCalled()
  })

  it('no encoder: a failed job shows the sentence and opens the page of Microsoft', () => {
    const open = vi.fn()
    vi.stubGlobal('open', open)
    useStudio.setState({ jobs: [{ id: 'j1', kind: 'render', label: 'Render', state: 'failed', progress: 0, error: noEncoder.message, errorCode: 'NoEncoder', errorUrl: PAGE } as never] })
    render(<JobsPanel />)
    expect(screen.getByText(ko.errors.code.NoEncoder)).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: ko.errors.openMicrosoft }))
    expect(open.mock.calls[0]![0]).toBe(PAGE)
  })
})
