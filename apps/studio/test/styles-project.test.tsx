// Styles and the project (spec 2026-12-11-styles-design.md, Studio): the New project dialog offers None and the styles
// and sends `style`; File › Save as style… asks for a name and hands the request to the agent's composer (English or
// Korean); History says "Use style: Neon" in words.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { NewProjectDialog } from '../src/panels/NewProjectDialog'
import { SaveStyleDialog } from '../src/panels/SaveStyleDialog'
import { ProjectBar } from '../src/panels/Layout'
import { describeEdit } from '../src/panels/HistoryPanel'
import { en } from '../src/i18n/en'
import { ko } from '../src/i18n/ko'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

type Call = { method: string; url: string; body: any }
let calls: Call[] = []
const posts = (url: string) => calls.filter((c) => c.method === 'POST' && c.url === url)

const NEON = { id: 'neon', name: 'Neon', version: 2, description: 'bright nights', at: '2026-12-11T10:00:00Z' }
const NOIR = { id: 'noir', name: 'Noir', version: 1, at: '2026-12-10T10:00:00Z' }

beforeEach(() => {
  calls = []
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const u = String(url)
    const method = init?.method ?? 'GET'
    calls.push({ method, url: u, body: init?.body ? JSON.parse(init.body) : undefined })
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (u === '/api/styles') return ok({ styles: [NEON, NOIR], pin: null })
    if (u === '/api/recent') return ok({ projects: [] })
    if (u === '/api/history?summary=1') return ok({ entries: [], runs: [] })
    return ok({})
  })
  useStudio.setState({ lang: 'en', styles: { styles: [NEON, NOIR] as never, pin: null }, agentOpen: false, agentDraft: null })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ project: null, dir: null, sequences: new Map(), currentSequence: null, lang: 'en', styles: null, agentOpen: false, agentDraft: null, saveStyle: false })
})

const fill = (d: HTMLElement) => {
  fireEvent.change(within(d).getByLabelText('Folder'), { target: { value: 'D:/영상/Promo' } })
}

describe('New project › Style', () => {
  it('offers None first, then the styles, and sends the chosen style', async () => {
    render(<NewProjectDialog onClose={() => {}} />)
    const d = screen.getByRole('dialog', { name: 'New project' })
    fill(d)
    const select = within(d).getByLabelText('Style') as HTMLSelectElement
    expect([...select.options].map((o) => o.textContent)).toEqual(['None', 'Neon', 'Noir'])
    expect(select.value).toBe('')
    fireEvent.change(select, { target: { value: 'neon' } })
    fireEvent.click(within(d).getByRole('button', { name: 'Create' }))
    await waitFor(() => expect(posts('/api/project/create')[0]?.body).toEqual({ dir: 'D:/영상/Promo', name: 'Promo', fps: 30, width: 1920, height: 1080, style: 'neon' }))
  })

  it('sends no style when None stays chosen, and hides the field when there are no styles', async () => {
    render(<NewProjectDialog onClose={() => {}} />)
    const d = screen.getByRole('dialog', { name: 'New project' })
    fill(d)
    fireEvent.click(within(d).getByRole('button', { name: 'Create' }))
    await waitFor(() => expect(posts('/api/project/create')[0]?.body).toEqual({ dir: 'D:/영상/Promo', name: 'Promo', fps: 30, width: 1920, height: 1080 }))
    cleanup()
    useStudio.setState({ styles: { styles: [], pin: null } })
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ styles: [], pin: null }), { status: 200 }))
    render(<NewProjectDialog onClose={() => {}} />)
    expect(screen.queryByLabelText('Style')).toBeNull()
  })

  it('is in Korean', () => {
    useStudio.setState({ lang: 'ko' })
    render(<NewProjectDialog onClose={() => {}} />)
    const select = within(screen.getByRole('dialog')).getByLabelText('스타일') as HTMLSelectElement
    expect(select.options[0]!.textContent).toBe('없음')
  })
})

describe('File › Save as style…', () => {
  function open() {
    const fx = buildFixture()
    useStudio.setState({ project: fx.project, dir: 'C:/work/Fx', sequences: fx.sequences, currentSequence: fx.seqId, selection: [] })
    render(
      <>
        <ProjectBar />
        <SaveStyleDialog />
      </>,
    )
    fireEvent.click(screen.getByRole('menuitem', { name: 'File' }))
  }

  it('is disabled without a project', () => {
    render(<ProjectBar />)
    fireEvent.click(screen.getByRole('menuitem', { name: 'File' }))
    expect((screen.getByRole('menuitem', { name: 'Save as style…' }) as HTMLButtonElement).getAttribute('aria-disabled')).toBe('true')
  })

  it('asks for a name, then puts the request in the agent’s composer', async () => {
    open()
    fireEvent.click(screen.getByRole('menuitem', { name: 'Save as style…' }))
    const d = await screen.findByRole('dialog', { name: 'Save as style' })
    const ask = within(d).getByRole('button', { name: 'Ask the agent' }) as HTMLButtonElement
    expect(ask.disabled).toBe(true)
    fireEvent.change(within(d).getByLabelText('Name'), { target: { value: 'Neon 밤' } })
    fireEvent.click(ask)
    expect(useStudio.getState().agentDraft).toBe('Save this project as a style named "Neon 밤".')
    expect(useStudio.getState().agentOpen).toBe(true)
    expect(screen.queryByRole('dialog', { name: 'Save as style' })).toBeNull()
  })

  it('Cancel and Escape close it without a request', async () => {
    open()
    fireEvent.click(screen.getByRole('menuitem', { name: 'Save as style…' }))
    const d = await screen.findByRole('dialog', { name: 'Save as style' })
    fireEvent.keyDown(d, { key: 'Escape' })
    expect(screen.queryByRole('dialog', { name: 'Save as style' })).toBeNull()
    expect(useStudio.getState().agentDraft).toBeNull()
  })

  it('asks in Korean', async () => {
    useStudio.setState({ lang: 'ko' })
    const fx = buildFixture()
    useStudio.setState({ project: fx.project, dir: 'C:/work/Fx', sequences: fx.sequences, currentSequence: fx.seqId })
    useStudio.setState({ saveStyle: true })
    render(<SaveStyleDialog />)
    const d = await screen.findByRole('dialog', { name: '스타일로 저장' })
    fireEvent.change(within(d).getByLabelText('이름'), { target: { value: '네온' } })
    fireEvent.click(within(d).getByRole('button', { name: '에이전트에게 부탁' }))
    expect(useStudio.getState().agentDraft).toBe('이 프로젝트를 "네온" 스타일로 저장해줘.')
  })
})

describe('History words for the style pin', () => {
  it('names Use, Update and Stop using, and their Undo and Redo', () => {
    expect(describeEdit('Use style Neon', en)).toBe('Use style: Neon')
    expect(describeEdit('Update style Neon', en)).toBe('Update style: Neon')
    expect(describeEdit('Stop using style Neon', en)).toBe('Stop using style: Neon')
    expect(describeEdit('Undo: Use style Neon', en)).toBe('Undo Use style: Neon')
    expect(describeEdit('Undo: Undo: Use style Neon', en)).toBe('Redo Use style: Neon')
    expect(describeEdit('Use style Neon', ko)).toBe('스타일 사용: Neon')
    expect(describeEdit('Update style Neon', ko)).toBe('스타일 업데이트: Neon')
    expect(describeEdit('Stop using style Neon', ko)).toBe('스타일 사용 중지: Neon')
    expect(describeEdit('Undo: Use style Neon', ko)).toBe('스타일 사용: Neon 실행 취소')
  })
})
