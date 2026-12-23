// What models take on the disk, removing one, moving their folder, and the drive that is not there
// (panels/ModelStorage.tsx, ModelsNotice.tsx).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { ApiError } from '../src/api'
import { plainError } from '../src/errors'
import { en } from '../src/i18n/en'
import { ModelStorage } from '../src/panels/ModelStorage'
import { ModelsNotice } from '../src/panels/ModelsNotice'
import { useStudio } from '../src/store'
import { ConfirmDialog } from '../src/ui/ConfirmDialog'

const GB = 1024 ** 3
type Call = { method: string; url: string; body: any }
let calls: Call[]
let folder: any
let storage: any
let answers: Record<string, { status?: number; body: unknown }>

const row = (over: object) => ({ kind: 'model', id: 'paint', name: 'Paint', bytes: 30 * GB, python: 0, remove: true, ...over })
beforeEach(() => {
  calls = []
  answers = {}
  folder = { folder: 'C:\\Users\\me\\.ovs\\models', usual: true, there: true, moving: false }
  storage = {
    measuring: false,
    free: 120 * GB,
    sizes: {
      total: 46.5 * GB,
      python: 8 * GB,
      rows: [
        row({ usedBy: { looks: ['Noir'], techniques: ['Zoom', 'Pan'], styles: [] } }),
        row({ kind: 'python', id: 'python', name: 'python', bytes: 8 * GB, python: 8 * GB, remove: false }),
        row({ kind: 'shared', id: 'org/both', name: 'org/both', bytes: 5 * GB, by: ['Paint', 'Sketch'], remove: false }),
        row({ kind: 'leftPython', id: 'old', name: 'old', bytes: 3 * GB, python: 3 * GB }),
        row({ kind: 'addon', id: 'ink', name: 'Ink', bytes: 0.5 * GB }),
      ],
    },
  }
  vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
    const method = init?.method ?? 'GET'
    const u = String(url)
    calls.push({ method, url: u, body: init?.body ? JSON.parse(String(init.body)) : undefined })
    const json = (v: unknown, status = 200) => new Response(JSON.stringify(v), { status })
    const a = answers[`${method} ${u}`]
    if (a) return json(a.body, a.status)
    if (u === '/api/models/folder') return json(folder)
    if (u.startsWith('/api/models/storage')) return json(storage)
    return json({})
  })
  useStudio.setState({ lang: 'en', jobs: [], toast: null })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  delete (window as any).ovsDesktop
  useStudio.setState({ jobs: [], confirm: null })
})
const sent = (method: string) => calls.filter((c) => c.method === method)
const show = () => render(<><ModelStorage /><ConfirmDialog /></>)
const click = (name: string | RegExp) => fireEvent.click(screen.getByRole('button', { name }))
const picker = (path: string) => ((window as any).ovsDesktop = { shell: 'x', pick: async () => [path] })
const refused = (code: string, more = {}) => ({ status: 409, body: { error: { code, message: 'core text', ...more } } })

it('says why a model or an add-on whose files were not checked does not run', () => {
  const said = (code: string) => plainError(new ApiError(409, { code, message: 'core text' }), en)
  expect(said('ModelNotChecked')).toBe('The files of this model were changed or not checked. Install it again; files that are right are kept.')
  expect(said('ModelCheckOffline')).toBe('The files here could not be checked. Connect to the internet, then install again.')
  expect(said('ModelDownloadDiffers')).toBe('A downloaded file is not the one Hugging Face says it is. Try again later.')
  expect(said('AddonNotUsed')).toBe('This add-on is not used, for its file is blocked or changed. Remove it.')
})

describe('what takes space', () => {
  it('names a model that is there but was not checked', async () => {
    storage.sizes.rows = [row({ unchecked: true })]
    show()
    expect((await screen.findByRole('listitem')).textContent).toBe('PaintNot checked30\u00a0GBRemove')
  })

  it('lists the largest first with the total and what is free, and names what is not a model', async () => {
    show()
    const rows = within(await screen.findByRole('list', { name: 'What takes space' })).getAllByRole('listitem')
    expect(rows.map((r) => r.textContent)).toEqual([
      'Paint30\u00a0GBRemove',
      'Python for all models8\u00a0GB',
      'Shared filesShared by Paint, Sketch5\u00a0GB',
      'oldUnused Python3\u00a0GBRemove',
      'InkAdd-on512\u00a0MBRemove',
    ])
    expect(screen.getByText('47 GB used, 120 GB free')).toBeTruthy()
  })

  it('says what stops working before a model goes, and only then removes it', async () => {
    show()
    fireEvent.click(await screen.findByRole('button', { name: 'Remove Paint' }))
    let ask = screen.getByRole('dialog')
    expect(ask.textContent).toContain('This frees 30\u00a0GB')
    expect(ask.textContent).toContain('These stop working: Looks: Noir. Techniques: Zoom, Pan.')
    fireEvent.click(within(ask).getByRole('button', { name: 'Cancel' }))
    expect(sent('DELETE')).toEqual([])
    click('Remove Paint')
    ask = screen.getByRole('dialog')
    fireEvent.click(within(ask).getByRole('button', { name: 'Remove' }))
    await waitFor(() => expect(sent('DELETE').map((c) => c.url)).toEqual(['/api/models/paint']))
  })

  it('says that what cannot come back cannot: a model the agent made, one OVS took back, an add-on from a file', async () => {
    storage.sizes.rows = [row({}), row({ id: 'mine', name: 'Mine', from: 'agent' }), row({ id: 'ovs.gone', name: 'Gone', from: 'takenBack' }), row({ kind: 'addon', id: 'ink', name: 'Ink', from: 'file' })]
    show()
    const said = async (name: string) => {
      fireEvent.click(await screen.findByRole('button', { name: `Remove ${name}` }))
      const text = screen.getByRole('dialog').textContent
      fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Cancel' }))
      return text
    }
    expect(await said('Paint')).toContain('To use it again, it has to be downloaded again.')
    const [mine, gone, ink] = [await said('Mine'), await said('Gone'), await said('Ink')]
    expect(mine).toContain("This frees 30\u00a0GB. Your agent made it, so it can't be downloaded again.")
    expect(gone).toContain("This frees 30\u00a0GB. OVS took it back, so it can't be installed again.")
    expect(ink).toContain('It came from a file on this PC. To use it again, you need that file.')
    for (const x of [mine, gone, ink]) expect(x).not.toContain('it has to be downloaded again')
  })

  it('clears a Python nothing uses by its own way', async () => {
    show()
    fireEvent.click(await screen.findByRole('button', { name: 'Remove old' }))
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Remove' }))
    await waitFor(() => expect(sent('POST')).toEqual([{ method: 'POST', url: '/api/models/storage/clear', body: { id: 'old', python: true } }]))
  })
})

describe('moving the models', () => {
  const look = { folder: 'E:\\ovs-models', usual: false, bytes: 40 * GB, free: 900 * GB, detachable: false, others: [], resumes: false }
  it('says what it means before anything is copied, a slow drive first of all', async () => {
    picker('E:\\')
    answers['POST /api/models/folder/look'] = { body: { ...look, slow: 'usb', detachable: true, others: ['a', 'b'] } }
    show()
    fireEvent.click(await screen.findByRole('button', { name: 'Move' }))
    const group = await screen.findByRole('group', { name: 'Move' })
    for (const s of ['Move to E:\\ovs-models', '40\u00a0GB to copy, 900\u00a0GB free there.', en.storage.slow.usb, en.storage.detachable, '2 files in the current folder are not from OVS.', en.storage.stays]) expect(group.textContent).toContain(s)
    expect(sent('POST').map((c) => c.url)).toEqual(['/api/models/folder/look'])
    answers['POST /api/models/folder/move'] = { body: { id: 'j1', kind: 'move-models', label: 'x', subject: look.folder, state: 'running', progress: 0.254, log: [] } }
    fireEvent.click(within(group).getByRole('button', { name: 'Move' }))
    await screen.findByText('Moving the models: 25%')
    expect(sent('POST').at(-1)).toMatchObject({ url: '/api/models/folder/move', body: { folder: 'E:\\ovs-models' } })
    expect((screen.getByRole('button', { name: 'Remove Paint' }) as HTMLButtonElement).disabled).toBe(true)
    click('Cancel')
    await waitFor(() => expect(sent('POST').at(-1)?.url).toBe('/api/jobs/j1/cancel'))
  })

  it('says why a folder cannot be used', async () => {
    picker('E:\\x')
    answers['POST /api/models/folder/look'] = refused('CloudFolder', { about: 'OneDrive' })
    show()
    fireEvent.click(await screen.findByRole('button', { name: 'Move' }))
    expect((await screen.findByRole('alert')).textContent).toBe(en.storage.refused.CloudFolder)
  })

  it('uses a folder that has them already without copying', async () => {
    picker('E:\\')
    answers['POST /api/models/folder/look'] = { body: { ...look, holds: 40 * GB } }
    show()
    fireEvent.click(await screen.findByRole('button', { name: 'Move' }))
    const group = await screen.findByRole('group', { name: 'Move' })
    expect(group.querySelector('p')!.textContent).toBe(look.folder)
    expect(group.textContent).toContain('Models in the current folder stay there, but OVS no longer sees them.')
    fireEvent.click(within(group).getByRole('button', { name: 'Use' }))
    await waitFor(() => expect(sent('POST').at(-1)).toMatchObject({ url: '/api/models/folder/use', body: { folder: look.folder } }))
  })

  it('takes a typed path where there is no picker', async () => {
    answers['POST /api/models/folder/look'] = { body: look }
    show()
    fireEvent.click(await screen.findByRole('button', { name: 'Move' }))
    fireEvent.change(screen.getByRole('textbox', { name: 'Folder path' }), { target: { value: 'E:\\m' } })
    click('Check')
    await waitFor(() => expect(sent('POST').at(-1)).toMatchObject({ url: '/api/models/folder/look', body: { folder: 'E:\\m' } }))
  })

  it('deletes the old folder only after a question of its own', async () => {
    folder = { folder: 'E:\\ovs-models', usual: false, there: true, moving: false, left: { state: 'old', folder: 'C:\\old', usual: true, bytes: 40 * GB, why: null, file: null } }
    answers['POST /api/models/folder/old/delete'] = { body: { files: 3, bytes: 39 * GB, kept: ['C:\\old\\hf\\mine.txt'], away: false } }
    show()
    fireEvent.click(await screen.findByRole('button', { name: 'Delete old' }))
    const ask = screen.getByRole('dialog')
    expect(ask.textContent).toContain('C:\\old')
    expect(sent('POST')).toEqual([])
    fireEvent.click(within(ask).getByRole('button', { name: 'Delete old' }))
    await waitFor(() => expect(useStudio.getState().toast).toBe('39\u00a0GB freed. 1 file was not deleted: mine.txt'))
  })

  it('keeps what a move left on a drive that is away in mind, and offers no way to change it', async () => {
    const left = { state: 'old', folder: 'E:\\ovs-models', usual: false, there: false, bytes: GB, why: null, file: null }
    folder = { folder: 'F:\\ovs-models', usual: false, there: true, moving: false, left }
    answers['POST /api/models/folder/again'] = { body: folder }
    show()
    expect(await screen.findByText(en.storage.leftAway('E:\\ovs-models'))).toBeTruthy()
    for (const b of ['Delete old', 'Continue', 'Delete copy']) expect(screen.queryByRole('button', { name: b })).toBeNull()
    click('Look again')
    await waitFor(() => expect(useStudio.getState().toast).toBe('Still not found.'))
    click('Forget')
    await waitFor(() => expect(sent('POST').at(-1)?.url).toBe('/api/models/folder/old/keep'))
    // Nothing to decide now: not at the top of the window.
    cleanup()
    render(<ModelsNotice />)
    await act(async () => void (await new Promise((r) => setTimeout(r, 30))))
    expect(screen.queryByRole('region', { name: 'Models folder' })).toBeNull()
  })

  it('says that another OVS uses the old folder by now, and offers only to forget it', async () => {
    const left = { state: 'old', folder: 'E:\\ovs-models', usual: false, there: false, taken: true, bytes: GB, why: null, file: null }
    folder = { folder: 'F:\\ovs-models', usual: false, there: true, moving: false, left }
    show()
    expect(await screen.findByText('Another OVS uses E:\\ovs-models now.')).toBeTruthy()
    for (const b of ['Delete old', 'Look again']) expect(screen.queryByRole('button', { name: b })).toBeNull()
    click('Forget')
    await waitFor(() => expect(sent('POST').at(-1)?.url).toBe('/api/models/folder/old/keep'))
  })

  it('says so when the old folder went away before it was deleted', async () => {
    const left = { state: 'old', folder: 'E:\\ovs-models', usual: false, there: true, bytes: GB, why: null, file: null }
    folder = { folder: 'F:\\ovs-models', usual: false, there: true, moving: false, left }
    answers['POST /api/models/folder/old/delete'] = { body: { files: 0, bytes: 0, kept: [], away: true } }
    show()
    fireEvent.click(await screen.findByRole('button', { name: 'Delete old' }))
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Delete old' }))
    await waitFor(() => expect(useStudio.getState().toast).toBe(en.storage.leftAway('E:\\ovs-models')))
  })

  it('a stopped move says why and goes on to the same folder', async () => {
    folder.left = { state: 'copy', folder: 'E:\\ovs-models', usual: false, bytes: 40 * GB, why: 'full', file: null }
    show()
    expect(await screen.findByText(en.storage.stopped)).toBeTruthy()
    expect(screen.getByText('The drive is full.')).toBeTruthy()
    click('Continue')
    await waitFor(() => expect(sent('POST').at(-1)).toMatchObject({ url: '/api/models/folder/move', body: { folder: 'E:\\ovs-models' } }))
  })
})

describe('the notice at the top', () => {
  const notice = () => screen.findByRole('region', { name: 'Models folder' })
  const none = async () => {
    await act(async () => void (await new Promise((r) => setTimeout(r, 30))))
    expect(screen.queryByRole('region', { name: 'Models folder' })).toBeNull()
  }
  it('is not there when all is well', async () => {
    render(<ModelsNotice />)
    await none()
  })

  it('says that the drive is missing, looks again, and asks before going back', async () => {
    folder = { folder: 'E:\\ovs-models', usual: false, there: false, moving: false }
    answers['POST /api/models/folder/again'] = { body: folder }
    render(<><ModelsNotice /><ConfirmDialog /></>)
    expect((await notice()).textContent).toContain('The drive with the models is not connected.')
    click('Look again')
    await waitFor(() => expect(useStudio.getState().toast).toBe('Still not found.'))
    click('Usual folder')
    expect(sent('POST').map((c) => c.url)).toEqual(['/api/models/folder/again'])
    folder = { folder: 'C:\\m', usual: true, there: true, moving: false }
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Usual folder' }))
    await waitFor(() => expect(sent('POST').at(-1)?.url).toBe('/api/models/folder/usual'))
  })

  it('measures again, and says so to the lists of models, once the drive is back', async () => {
    folder = { folder: 'E:\\ovs-models', usual: false, there: false, moving: false }
    const heard = vi.fn()
    window.addEventListener('ovs:models-folder', heard)
    show()
    const look = await screen.findByRole('button', { name: en.storage.lookAgain })
    const measured = () => calls.filter((c) => c.url === '/api/models/storage?again=1').length
    const before = measured()
    folder = { ...folder, there: true }
    answers['POST /api/models/folder/again'] = { body: folder }
    fireEvent.click(look)
    await waitFor(() => expect(measured()).toBe(before + 1))
    expect(heard).toHaveBeenCalledTimes(1)
    window.removeEventListener('ovs:models-folder', heard)
  })

  it('goes for now with Later', async () => {
    folder.left = { state: 'old', folder: 'C:\\old', usual: true, bytes: GB, why: null, file: null }
    render(<ModelsNotice />)
    fireEvent.click(within(await notice()).getByRole('button', { name: 'Later' }))
    expect(sent('POST')).toEqual([])
  })
})

it('an install that does not fit says what is short and where to go', () => {
  const said = (more: object) => plainError(new ApiError(409, { code: 'NotEnoughDisk', message: 'x', name: 'Paint', needGb: 31.4, freeGb: 4.25, ...more }), en)
  expect(said({ python: false })).toBe('Paint needs 31\u00a0GB, and 4.3\u00a0GB is free. Move the models to another drive in Settings › Models.')
  expect(said({ python: true })).toContain('Python')
  expect(plainError(new ApiError(409, { code: 'ModelsAway', message: 'x' }), en)).toBe(en.storage.refused.ModelsAway)
  expect(plainError(new ApiError(409, { code: 'ModelsMove.gone', message: 'x' }), en)).toBe(`${en.storage.stopped} ${en.storage.why.gone}`)
})
