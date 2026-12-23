// Before a render: the licences of the assets the video uses (GET /api/render/licences). Nothing to say → no dialog;
// otherwise a list with Copy credits, Export anyway and Cancel (plan 2c, Decisions 1 and 16).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { startAction } from '../src/actions'
import { useStudio } from '../src/store'
import { LicenceCheckDialog } from '../src/panels/LicenceCheckDialog'
import { LicenceBadge } from '../src/ui/LicenceBadge'

const CLEAR = { status: { use: 'commercial', credit: false }, items: [], credits: [] }
const BUSY = {
  status: { use: 'nonCommercial', credit: true },
  items: [
    { name: 'FLUX.1 dev', licence: 'flux-1-dev-non-commercial-license', label: { use: 'nonCommercial', credit: false }, page: 'https://huggingface.co/black-forest-labs/FLUX.1-dev', why: 'bfl' },
    { name: 'Moody LoRA', licence: 'cc-by-nc-4.0', label: { use: 'nonCommercial', credit: true }, page: 'https://huggingface.co/x/moody', why: 'nc' },
    { name: 'Odd model', licence: 'other', label: { use: 'check', credit: false }, why: 'unknown' },
  ],
  credits: ['Moody LoRA — cc-by-nc-4.0 — https://huggingface.co/x/moody', 'Pretty Pics — cc-by-4.0 — https://huggingface.co/x/pp'],
}

let reply: { status: number; body: unknown }
let urls: string[]
let written: string[]

beforeEach(() => {
  urls = []
  written = []
  reply = { status: 200, body: CLEAR }
  vi.stubGlobal('fetch', async (url: string) => {
    urls.push(String(url))
    return new Response(JSON.stringify(reply.body), { status: reply.status })
  })
  vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText: async (s: string) => void written.push(s) } })
  useStudio.setState({ lang: 'en', project: { mainSequence: 'main' } as never, currentSequence: 'seq 1', renderOpen: false })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ lang: 'en', project: null, renderOpen: false, licenceCheck: null })
})

describe('the licence check before a render', () => {
  it('shows nothing when the video is clear, and goes on to the Export video dialog', async () => {
    render(<LicenceCheckDialog />)
    await startAction('render')
    expect(urls).toEqual(['/api/render/licences?sequence=seq%201'])
    expect(screen.queryByRole('dialog')).toBeNull()
    expect(useStudio.getState().renderOpen).toBe(true)
  })

  it('goes on without a dialog when the core does not know the route or fails', async () => {
    render(<LicenceCheckDialog />)
    reply = { status: 404, body: { error: { code: 'NotFound', message: 'no' } } }
    await startAction('render')
    expect(useStudio.getState().renderOpen).toBe(true)
    useStudio.setState({ renderOpen: false })
    reply = { status: 500, body: { error: { code: 'Internal', message: 'boom' } } }
    await startAction('render')
    expect(useStudio.getState().renderOpen).toBe(true)
    expect(screen.queryByRole('dialog')).toBeNull()
  })

  it('lists the items with a badge, a reason and a link', async () => {
    reply = { status: 200, body: BUSY }
    render(<LicenceCheckDialog />)
    void startAction('render')
    const dialog = await screen.findByRole('dialog', { name: 'Before you export' })
    expect(useStudio.getState().renderOpen).toBe(false)
    const rows = within(dialog).getAllByRole('listitem')
    expect(rows).toHaveLength(3)
    expect(rows[0]!.textContent).toContain('FLUX.1 dev')
    expect(rows[0]!.textContent).toContain('Non-commercial')
    expect(rows[0]!.textContent).toContain('Needs a commercial licence from Black Forest Labs')
    expect(rows[1]!.textContent).toContain('Not for commercial use')
    expect(rows[1]!.textContent).toContain('Credit required')
    expect(rows[2]!.textContent).toContain('Check licence')
    expect(within(rows[2]!).getByText('Other licence')).toBeTruthy() // no page: the licence is still shown, as text, by name
    expect(rows[2]!.textContent).toContain('The licence is not clear. Check it before commercial use.')
    expect(within(rows[0]!).getByRole('button', { name: 'Open licence page: FLUX.1 [dev] Non-Commercial License' })).toBeTruthy()
    expect(within(rows[2]!).queryByRole('button', { name: /Open licence page/ })).toBeNull()
  })

  it('Copy credits writes the credit lines, one per line', async () => {
    reply = { status: 200, body: BUSY }
    render(<LicenceCheckDialog />)
    void startAction('render')
    const dialog = await screen.findByRole('dialog')
    expect(within(dialog).getByText(/Pretty Pics — cc-by-4.0/)).toBeTruthy()
    fireEvent.click(within(dialog).getByRole('button', { name: 'Copy credits' }))
    await waitFor(() => expect(written).toEqual([BUSY.credits.join('\n')]))
  })

  it('credits alone (nothing to warn about) still show the dialog, without a Copy credits for nothing', async () => {
    reply = { status: 200, body: { status: { use: 'commercial', credit: true }, items: [], credits: ['A — cc-by-4.0 — p'] } }
    render(<LicenceCheckDialog />)
    void startAction('render')
    const dialog = await screen.findByRole('dialog')
    expect(within(dialog).queryAllByRole('listitem')).toHaveLength(0)
    expect(within(dialog).getByRole('button', { name: 'Copy credits' })).toBeTruthy()
  })

  it('Export anyway continues to the Export video dialog', async () => {
    reply = { status: 200, body: BUSY }
    render(<LicenceCheckDialog />)
    const done = startAction('render')
    fireEvent.click(await screen.findByRole('button', { name: 'Export anyway' }))
    await done
    expect(useStudio.getState().renderOpen).toBe(true)
    expect(screen.queryByRole('dialog')).toBeNull()
  })

  it('Cancel stops: no Render video dialog', async () => {
    reply = { status: 200, body: BUSY }
    render(<LicenceCheckDialog />)
    const done = startAction('render')
    fireEvent.click(await screen.findByRole('button', { name: 'Cancel' }))
    await done
    expect(useStudio.getState().renderOpen).toBe(false)
    expect(screen.queryByRole('dialog')).toBeNull()
  })

  it('shows a page that is not http(s) as plain text, not a link', async () => {
    reply = { status: 200, body: { ...BUSY, items: [{ ...BUSY.items[0], page: 'javascript:alert(1)' }] } }
    render(<LicenceCheckDialog />)
    void startAction('render')
    const dialog = await screen.findByRole('dialog')
    expect(within(dialog).queryByRole('button', { name: /Open licence page/ })).toBeNull()
    expect(within(dialog).getByText('FLUX.1 [dev] Non-Commercial License')).toBeTruthy()
  })

  it('says so when the clipboard refuses', async () => {
    reply = { status: 200, body: BUSY }
    vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText: async () => Promise.reject(new Error('no')) } })
    render(<LicenceCheckDialog />)
    void startAction('render')
    fireEvent.click(await screen.findByRole('button', { name: 'Copy credits' }))
    expect((await screen.findByRole('alert')).textContent).toContain('Could not copy')
  })

  it('says so when there is no clipboard at all, not Copied', async () => {
    reply = { status: 200, body: BUSY }
    vi.stubGlobal('navigator', { ...navigator, clipboard: undefined })
    render(<LicenceCheckDialog />)
    void startAction('render')
    fireEvent.click(await screen.findByRole('button', { name: 'Copy credits' }))
    expect((await screen.findByRole('alert')).textContent).toContain('Could not copy')
    expect(screen.queryByText('Copied.')).toBeNull()
  })

  it('Escape and a click on the backdrop mean Cancel', async () => {
    reply = { status: 200, body: BUSY }
    render(<LicenceCheckDialog />)
    const a = startAction('render')
    fireEvent.keyDown(await screen.findByRole('dialog'), { key: 'Escape' })
    await a
    expect(useStudio.getState().renderOpen).toBe(false)
    expect(screen.queryByRole('dialog')).toBeNull()
    const b = startAction('render')
    const dialog = await screen.findByRole('dialog')
    fireEvent.pointerDown(dialog.parentElement!)
    fireEvent.click(dialog.parentElement!)
    await b
    expect(useStudio.getState().renderOpen).toBe(false)
    expect(screen.queryByRole('dialog')).toBeNull()
  })

  it('speaks Korean', async () => {
    useStudio.setState({ lang: 'ko' })
    reply = { status: 200, body: BUSY }
    render(<LicenceCheckDialog />)
    void startAction('render')
    const dialog = await screen.findByRole('dialog', { name: '내보내기 전에' })
    expect(within(dialog).getByRole('button', { name: '크레딧 복사' })).toBeTruthy()
    expect(within(dialog).getByRole('button', { name: '그래도 내보내기' })).toBeTruthy()
    expect(within(dialog).getByRole('button', { name: '취소' })).toBeTruthy()
    expect(within(dialog).getByText('Black Forest Labs의 상업용 라이선스가 필요해요')).toBeTruthy()
    expect(within(dialog).getAllByText('비상업적 사용만').length).toBeGreaterThan(0)
  })
})

describe('LicenceBadge', () => {
  it('says what the licence limits, and nothing of one that limits nothing', () => {
    const { rerender, container } = render(<LicenceBadge label={{ use: 'commercial', credit: false }} />)
    expect(container.textContent).toBe('')
    rerender(<LicenceBadge label={{ use: 'check', credit: true }} />)
    expect(screen.getByText('Check licence')).toBeTruthy()
    expect(screen.getByText('Credit required')).toBeTruthy()
    rerender(<LicenceBadge label={{ use: 'nonCommercial', credit: false }} />)
    expect(screen.getByText('Non-commercial')).toBeTruthy()
    expect(screen.queryByText('Credit required')).toBeNull()
    useStudio.setState({ lang: 'ko' })
    rerender(<LicenceBadge label={{ use: 'commercial', credit: true }} />)
    expect(container.textContent).toBe('출처 표기 필요')
  })
})
