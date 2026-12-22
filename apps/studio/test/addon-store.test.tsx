// The model library's Add-ons section (plan 2c, Task 10): a family picker, installed first, then verified, then
// Hugging Face; Install is the user's consent; removing asks first; a LoRA file from disk.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { ModelStore } from '../src/panels/ModelStore'
import { ConfirmDialog } from '../src/ui/ConfirmDialog'
import { useStudio } from '../src/store'

const label = (use: string, credit = false) => ({ use, credit })
const addon = (o: Record<string, unknown>) => ({
  id: 'x', name: 'X', kind: 'lora', label: label('commercial'), licence: 'apache-2.0', files: ['x.safetensors'], choices: [], bytes: 170_000_000,
  adult: false, gated: false, verified: false, installed: false, page: 'https://huggingface.co/o/x', ...o,
})
const pixel = addon({ id: 'nerijs--pixel-art-xl', name: 'pixel-art-xl', verified: true, repo: 'nerijs/pixel-art-xl', licence: 'creativeml-openrail-m', page: 'https://huggingface.co/nerijs/pixel-art-xl' })
const moody = addon({ id: 'hf--o--moody', name: 'moody', repo: 'o/moody', downloads: 12345, label: label('nonCommercial', true), licence: 'cc-by-nc-4.0' })
const many = addon({ id: 'hf--o--many', name: 'many', repo: 'o/many', files: [], choices: ['a.safetensors', 'b.safetensors'], bytes: 0 })
const ALL = { base: ['stabilityai/stable-diffusion-xl-base-1.0'], lora: true, controlnet: true, ipadapter: true }
const SDXL = { id: 'sdxl', name: 'SDXL', family: 'sdxl', installed: true, kind: 'image', license: 'OpenRAIL++', commercial: true, addons: ALL }
const Z = { id: 'z', name: 'Z-Image Turbo', family: 'z-image-turbo', installed: true, kind: 'image', addons: { base: ['Tongyi-MAI/Z-Image-Turbo'], lora: true, controlnet: false, ipadapter: false } }

let calls: { method: string; url: string; body: any }[] = []
let hf: () => { status: number; body: unknown }
let installed: unknown[]
let models: unknown[]
let post: (url: string, body: any) => { status: number; body: unknown }

beforeEach(() => {
  calls = []
  installed = []
  models = [SDXL]
  hf = () => ({ status: 200, body: { cards: [pixel, moody], hfFailed: false } })
  post = () => ({ status: 200, body: { id: 'j1', kind: 'install-addon', label: 'Install x', state: 'queued', progress: 0, log: [] } })
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const method = init?.method ?? 'GET'
    const body = init?.body ? JSON.parse(init.body) : undefined
    calls.push({ method, url: String(url), body })
    const reply = (status: number, v: unknown) => new Response(JSON.stringify(v), { status })
    const u = String(url)
    if (u.startsWith('/api/models/store')) return reply(200, { cards: [] })
    if (u === '/api/models') return reply(200, { gpu: { vendor: 'nvidia', name: 'x', vramGb: 24 }, models })
    if (u === '/api/addons') return reply(200, installed)
    if (u.startsWith('/api/addons/hf/preview')) return new Response(new Blob(['png']), { status: 200 })
    if (u.startsWith('/api/addons/hf')) {
      const r = hf()
      return reply(r.status, r.body)
    }
    if (method === 'POST') {
      const r = post(u, body)
      return reply(r.status, r.body)
    }
    if (method === 'DELETE') return reply(200, { removed: 'x' })
    return reply(200, {})
  })
  useStudio.setState({ lang: 'en', jobs: [], confirm: null })
  ;(URL as any).createObjectURL = vi.fn(() => 'blob:preview')
  ;(URL as any).revokeObjectURL = vi.fn()
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

async function open() {
  render(
    <>
      <ModelStore onClose={() => undefined} />
      <ConfirmDialog />
    </>,
  )
  fireEvent.click(await screen.findByRole('tab', { name: 'Add-ons' }))
}
const hfUrls = () => calls.filter((c) => c.url.startsWith('/api/addons/hf?')).map((c) => c.url)
const cardOf = async (name: string) => (await screen.findAllByTestId('addon-card')).find((c) => c.textContent?.includes(name))!

describe('the section switch', () => {
  it('Models stays the default; Add-ons asks for the family\'s add-ons', async () => {
    render(<ModelStore onClose={() => undefined} />)
    expect(await screen.findByRole('tablist', { name: 'Model library sections' })).toBeTruthy()
    fireEvent.click(screen.getByRole('tab', { name: 'Add-ons' }))
    await waitFor(() => expect(hfUrls()).toContain('/api/addons/hf?family=sdxl'))
    expect(screen.queryByRole('tablist', { name: 'Model library sections' })).toBeNull()
    fireEvent.click(screen.getByRole('tab', { name: 'Models' }))
    expect(await screen.findByRole('tablist', { name: 'Model library sections' })).toBeTruthy()
  })

  it('no installed family: an empty state that points to Models', async () => {
    models = [{ ...SDXL, installed: false }, { id: 'sam', name: 'SAM', installed: true, kind: 'mask' }]
    await open()
    expect(await screen.findByText(/Add-ons need an image or video model/)).toBeTruthy()
    expect(hfUrls()).toEqual([])
    fireEvent.click(screen.getByRole('button', { name: 'Open Models' }))
    expect(await screen.findByRole('tablist', { name: 'Model library sections' })).toBeTruthy()
  })

  it('the family picker lists installed families; the kind filter and search go to the core', async () => {
    models = [SDXL, Z]
    await open()
    await screen.findAllByTestId('addon-card')
    fireEvent.click(screen.getByRole('tab', { name: 'ControlNet' }))
    await waitFor(() => expect(hfUrls()).toContain('/api/addons/hf?family=sdxl&kind=controlnet'))
    fireEvent.change(screen.getByRole('searchbox', { name: 'Search add-ons' }), { target: { value: 'pixel' } })
    await waitFor(() => expect(hfUrls()).toContain('/api/addons/hf?family=sdxl&kind=controlnet&q=pixel'))
  })

  it('lists only families that take add-ons, and offers only the kinds the family takes', async () => {
    models = [{ ...SDXL, id: 'sana', name: 'Sana', family: 'sana', addons: { base: ['n/sana'], lora: false, controlnet: false, ipadapter: false } }, Z, { id: 'sam', name: 'SAM', installed: true }]
    await open()
    await screen.findAllByTestId('addon-card')
    const picker = screen.getByLabelText('Add-ons for') as HTMLSelectElement
    expect([...picker.options].map((o) => o.textContent)).toEqual(['Z-Image Turbo'])
    // Z-Image takes LoRA only: no ControlNet or IP-Adapter filter.
    expect(screen.getAllByRole('tab').map((t) => t.textContent)).toEqual(expect.arrayContaining(['All', 'LoRA']))
    expect(screen.queryByRole('tab', { name: 'ControlNet' })).toBeNull()
    expect(screen.queryByRole('tab', { name: 'IP-Adapter' })).toBeNull()
  })

  it('a kind the new family does not take falls back to All when the family changes', async () => {
    models = [SDXL, Z]
    await open()
    await screen.findAllByTestId('addon-card')
    fireEvent.click(screen.getByRole('tab', { name: 'ControlNet' }))
    await waitFor(() => expect(hfUrls()).toContain('/api/addons/hf?family=sdxl&kind=controlnet'))
    fireEvent.change(screen.getByLabelText('Add-ons for'), { target: { value: 'z-image-turbo' } })
    await waitFor(() => expect(hfUrls().at(-1)).toBe('/api/addons/hf?family=z-image-turbo'))
  })
})

describe('the lists', () => {
  it('Installed, then Verified, then From Hugging Face', async () => {
    installed = [{ ...addon({ id: 'hf--o--have', name: 'have', base: ALL.base, trigger: ['pxl style'] }), installed: true }]
    await open()
    await screen.findAllByTestId('addon-card')
    const heads = screen.getAllByRole('heading', { level: 3 }).map((h) => h.textContent)
    expect(heads).toEqual(['Installed', 'Verified', 'From Hugging Face'])
    const order = screen.getAllByTestId('addon-card').map((c) => c.getAttribute('data-id'))
    expect(order).toEqual(['hf--o--have', 'nerijs--pixel-art-xl', 'hf--o--moody'])
    // The installed one shows its trigger words.
    expect((await cardOf('have')).textContent).toContain('pxl style')
  })

  it('Installed shows only add-ons that fit the picked family; hidden adult ones stay', async () => {
    installed = [
      { ...addon({ id: 'a', name: 'fits' }), base: ['Stabilityai/Stable-Diffusion-XL-Base-1.0'], installed: true },
      { ...addon({ id: 'b', name: 'other model' }), base: ['x/other'], installed: true },
      { ...addon({ id: 'c', name: 'wrong kind', kind: 'ipadapter' }), base: ALL.base, installed: true },
      { id: 'd', kind: 'lora', adult: true, hidden: true, bytes: 5, installed: true },
    ]
    models = [Z, SDXL]
    await open()
    await screen.findAllByTestId('addon-card')
    fireEvent.change(screen.getByLabelText('Add-ons for'), { target: { value: 'sdxl' } })
    await waitFor(() => expect(hfUrls()).toContain('/api/addons/hf?family=sdxl'))
    const ids = () => screen.getAllByTestId('addon-card').map((c) => c.getAttribute('data-id'))
    await waitFor(() => expect(ids()).toEqual(expect.arrayContaining(['a', 'c', 'd'])))
    expect(ids()).not.toContain('b')
    fireEvent.change(screen.getByLabelText('Add-ons for'), { target: { value: 'z-image-turbo' } })
    await waitFor(() => expect(ids()).not.toContain('a'))
    expect(ids()).toContain('d')
    expect(ids()).not.toContain('c')
  })

  it('an installed card shows its saved picture from the core', async () => {
    installed = [{ ...addon({ id: 'hf--o--have', name: 'have', repo: 'o/have' }), base: ALL.base, preview: 'preview.png', installed: true }]
    hf = () => ({ status: 200, body: [] })
    await open()
    await waitFor(() => expect(calls.some((c) => c.url === '/api/addons/hf--o--have/preview')).toBe(true))
    expect(calls.some((c) => c.url.startsWith('/api/addons/hf/preview'))).toBe(false)
  })

  it('a card shows kind, badge (with credit), size, downloads and the source link', async () => {
    await open()
    const c = await cardOf('moody')
    expect(c.textContent).toContain('LoRA')
    expect(c.textContent).toContain('Non-commercial')
    expect(c.textContent).toContain('Credit required')
    expect(c.textContent).toContain('170\u00a0MB')
    expect(c.textContent).toContain('12,345')
    expect((within(c).getByRole('link', { name: 'Source' }) as HTMLAnchorElement).href).toBe('https://huggingface.co/o/x')
    // One that allows commercial use says nothing of it.
    expect((await cardOf('pixel-art-xl')).querySelector('.licence-badge')).toBeNull()
  })

  it('asks for nothing about adult add-ons: the server leaves them out', async () => {
    await open()
    await screen.findAllByTestId('addon-card')
    expect(hfUrls().every((u) => !/adult/i.test(u))).toBe(true)
    expect(calls.every((c) => !/adult/i.test(c.url))).toBe(true)
  })

  it('an installed adult add-on is a hidden card with Remove only', async () => {
    installed = [{ id: 'hf--o--spicy', kind: 'lora', adult: true, hidden: true, bytes: 0, installed: true }]
    hf = () => ({ status: 200, body: [] })
    await open()
    const c = await cardOf('Hidden add-on (adult content)')
    expect(within(c).getByRole('button', { name: 'Remove' })).toBeTruthy()
    expect(c.textContent).not.toContain('hf--o--spicy')
    expect(within(c).queryByRole('button', { name: 'Install' })).toBeNull()
    // No size known (0): no empty line of facts.
    expect(c.querySelector('.store-meta')).toBeNull()
  })

  it('a hidden add-on that is blocked says so, with Remove', async () => {
    installed = [{ id: 'hf--o--spicy', kind: 'lora', adult: true, hidden: true, bytes: 1_000_000, installed: true, blocked: 'malware' }]
    hf = () => ({ status: 200, body: [] })
    await open()
    const c = await cardOf('Hidden add-on (adult content)')
    expect(c.textContent).toContain('Blocked by the verified list')
    expect(within(c).getByRole('button', { name: 'Remove' })).toBeTruthy()
  })

  it('a blocked add-on says so and offers Remove', async () => {
    installed = [{ ...addon({ id: 'hf--o--bad', name: 'bad', blocked: 'malware' }), base: ALL.base, installed: true }]
    hf = () => ({ status: 200, body: [] })
    await open()
    const c = await cardOf('bad')
    expect(c.textContent).toContain('Blocked by the verified list')
    expect(within(c).getByRole('button', { name: 'Remove' })).toBeTruthy()
  })

  it('every repository failed (502): a retry note', async () => {
    let n = 0
    hf = () => (++n === 1 ? { status: 502, body: { error: { code: 'HubUnavailable', message: 'down' } } } : { status: 200, body: [moody] })
    await open()
    expect(await screen.findByText(/Could not reach Hugging Face/)).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Retry' }))
    expect(await cardOf('moody')).toBeTruthy()
  })

  it('Hugging Face could not be read: the verified cards still show, with the retry note', async () => {
    hf = () => ({ status: 200, body: { cards: [pixel], hfFailed: true } })
    await open()
    expect(await cardOf('pixel-art-xl')).toBeTruthy()
    expect(screen.getByText(/Could not reach Hugging Face/)).toBeTruthy()
    expect(screen.getByRole('heading', { name: 'Verified' })).toBeTruthy()
  })

  it('an older core answers the cards alone: still shown', async () => {
    hf = () => ({ status: 200, body: [moody] })
    await open()
    expect(await cardOf('moody')).toBeTruthy()
    expect(screen.queryByText(/Could not reach Hugging Face/)).toBeNull()
  })

  it('fetches the preview picture with the token as a blob and lets it go on leaving', async () => {
    const { unmount } = render(<ModelStore onClose={() => undefined} />)
    fireEvent.click(await screen.findByRole('tab', { name: 'Add-ons' }))
    await waitFor(() => expect(calls.some((c) => c.url === '/api/addons/hf/preview?repo=o%2Fmoody')).toBe(true))
    await waitFor(() => expect(screen.getAllByRole('img').some((i) => i.getAttribute('src') === 'blob:preview')).toBe(true))
    unmount()
    expect((URL as any).revokeObjectURL).toHaveBeenCalledWith('blob:preview')
  })
})

describe('previews', () => {
  it('are fetched four at a time, and aborted when the section goes away', async () => {
    const many = Array.from({ length: 6 }, (_, i) => addon({ id: `hf--o--m${i}`, name: `m${i}`, repo: `o/m${i}` }))
    hf = () => ({ status: 200, body: many })
    const pending: { url: string; resolve: () => void; signal?: AbortSignal }[] = []
    const base = globalThis.fetch
    vi.stubGlobal('fetch', (url: string, init?: { signal?: AbortSignal }) => {
      if (!String(url).startsWith('/api/addons/hf/preview')) return (base as any)(url, init)
      return new Promise((resolve) => pending.push({ url: String(url), signal: init?.signal, resolve: () => resolve(new Response(new Blob(['png']), { status: 200 })) }))
    })
    const { unmount } = render(<ModelStore onClose={() => undefined} />)
    fireEvent.click(await screen.findByRole('tab', { name: 'Add-ons' }))
    await waitFor(() => expect(pending.length).toBe(4))
    await new Promise((r) => setTimeout(r, 30))
    expect(pending.length).toBe(4)
    pending[0]!.resolve()
    await waitFor(() => expect(pending.length).toBe(5))
    unmount()
    expect(pending.slice(1, 5).every((p) => p.signal?.aborted)).toBe(true)
  })

  it('a changed route lets the old picture go', async () => {
    const { usePreview } = await import('../src/panels/AddonStore')
    let n = 0
    ;(URL as any).createObjectURL = vi.fn(() => `blob:${++n}`)
    function Show({ route }: { route: string }) {
      const { src } = usePreview(route)
      return <i data-testid="src">{src}</i>
    }
    const { rerender } = render(<Show route="/api/addons/a/preview" />)
    await waitFor(() => expect(screen.getByTestId('src').textContent).toBe('blob:1'))
    rerender(<Show route="/api/addons/b/preview" />)
    await waitFor(() => expect(screen.getByTestId('src').textContent).toBe('blob:2'))
    expect((URL as any).revokeObjectURL).toHaveBeenCalledWith('blob:1')
  })
})

describe('installing', () => {
  it('a Hugging Face card posts the repo, the family and the user as actor', async () => {
    await open()
    expect(within(await cardOf('moody')).getByRole('button', { name: 'Install' }).classList.contains('primary')).toBe(false)
    fireEvent.click(within(await cardOf('moody')).getByRole('button', { name: 'Install' }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/addons/install')?.body).toEqual({ repo: 'o/moody', family: 'sdxl', actor: { kind: 'human', name: 'user' } }))
    await waitFor(() => expect(useStudio.getState().jobs.map((j) => j.id)).toContain('j1'))
  })

  it('a verified card posts its id', async () => {
    await open()
    fireEvent.click(within(await cardOf('pixel-art-xl')).getByRole('button', { name: 'Install' }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/addons/install')?.body).toEqual({ verified: 'nerijs--pixel-art-xl', family: 'sdxl', actor: { kind: 'human', name: 'user' } }))
  })

  it('a repository with several files shows a select, and Install waits for a pick', async () => {
    hf = () => ({ status: 200, body: [many] })
    await open()
    const c = await cardOf('many')
    const install = within(c).getByRole('button', { name: 'Install' }) as HTMLButtonElement
    expect(install.disabled).toBe(true)
    fireEvent.change(within(c).getByLabelText('File'), { target: { value: 'b.safetensors' } })
    expect(install.disabled).toBe(false)
    fireEvent.click(install)
    await waitFor(() => expect(calls.find((c) => c.url === '/api/addons/install')?.body).toMatchObject({ repo: 'o/many', file: 'b.safetensors' }))
  })

  it('an installed card says Installed and has no Install; an unfit one says why', async () => {
    hf = () => ({ status: 200, body: [{ ...moody, installed: true }, { ...many, why: 'onlyPickle', choices: [] }] })
    await open()
    expect((await cardOf('moody')).textContent).toContain('Installed')
    expect(within(await cardOf('moody')).queryByRole('button', { name: 'Install' })).toBeNull()
    const c = await cardOf('many')
    expect(c.textContent).toContain('only has pickled weights')
    expect((within(c).getByRole('button', { name: 'Install' }) as HTMLButtonElement).disabled).toBe(true)
  })

  it('a refusal is shown in the studio\'s words', async () => {
    post = () => ({ status: 409, body: { error: { code: 'AddonRefused', message: 'English', whyCode: 'otherBase' } } })
    await open()
    fireEvent.click(within(await cardOf('moody')).getByRole('button', { name: 'Install' }))
    await waitFor(() => expect(useStudio.getState().toast).toContain('made for another model'))
  })
})

describe('removing', () => {
  it('asks first, then deletes as the user', async () => {
    installed = [{ ...addon({ id: 'hf--o--have', name: 'have', base: ALL.base }), installed: true }]
    hf = () => ({ status: 200, body: [] })
    await open()
    fireEvent.click(within(await cardOf('have')).getByRole('button', { name: 'Remove' }))
    const ask = await screen.findByRole('dialog', { name: /Remove have/ })
    expect(calls.some((c) => c.method === 'DELETE')).toBe(false)
    fireEvent.click(within(ask).getByRole('button', { name: 'Remove' }))
    await waitFor(() => expect(calls.find((c) => c.method === 'DELETE')).toMatchObject({ url: '/api/addons/hf--o--have', body: { actor: { kind: 'human', name: 'user' } } }))
  })

  it('Cancel deletes nothing', async () => {
    installed = [{ ...addon({ id: 'hf--o--have', name: 'have', base: ALL.base }), installed: true }]
    hf = () => ({ status: 200, body: [] })
    await open()
    fireEvent.click(within(await cardOf('have')).getByRole('button', { name: 'Remove' }))
    fireEvent.click(within(await screen.findByRole('dialog', { name: /Remove have/ })).getByRole('button', { name: 'Cancel' }))
    await waitFor(() => expect(screen.queryByRole('dialog', { name: /Remove have/ })).toBeNull())
    expect(calls.some((c) => c.method === 'DELETE')).toBe(false)
  })
})

describe('adding a file', () => {
  it('a typed path, kind LoRA, the family and a licence go to /api/addons/import', async () => {
    post = (url) => (url === '/api/addons/import' ? { status: 200, body: { id: 'file--mine--abcd1234' } } : { status: 200, body: {} })
    await open()
    fireEvent.click(await screen.findByRole('button', { name: 'Add file' }))
    const form = screen.getByRole('dialog', { name: 'Add a LoRA file' })
    expect(within(form).getByText('LoRA')).toBeTruthy()
    fireEvent.change(within(form).getByLabelText('File path (.safetensors)'), { target: { value: 'C:\\Users\\김 철수\\my lora.safetensors' } })
    fireEvent.change(within(form).getByLabelText('Licence'), { target: { value: 'apache-2.0' } })
    fireEvent.click(within(form).getByRole('button', { name: 'Add' }))
    await waitFor(() =>
      expect(calls.find((c) => c.url === '/api/addons/import')?.body).toEqual({
        path: 'C:\\Users\\김 철수\\my lora.safetensors', kind: 'lora', family: 'sdxl', licence: 'apache-2.0', actor: { kind: 'human', name: 'user' },
      }),
    )
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Add a LoRA file' })).toBeNull())
  })

  it('the licence starts as Unknown and is left out then', async () => {
    await open()
    fireEvent.click(await screen.findByRole('button', { name: 'Add file' }))
    const form = screen.getByRole('dialog', { name: 'Add a LoRA file' })
    fireEvent.change(within(form).getByLabelText('File path (.safetensors)'), { target: { value: '/a/b.safetensors' } })
    fireEvent.click(within(form).getByRole('button', { name: 'Add' }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/addons/import')?.body).toEqual({ path: '/a/b.safetensors', kind: 'lora', family: 'sdxl', actor: { kind: 'human', name: 'user' } }))
  })
})

describe('adding a file with the desktop picker', () => {
  afterEach(() => {
    delete (globalThis as any).ovsDesktop
  })

  it('asks the system picker for a .safetensors file (in the studio\'s language) and uses its path', async () => {
    const pick = vi.fn(async () => ['C:\\Users\\김\\내 로라.safetensors'])
    ;(globalThis as any).ovsDesktop = { shell: 'electron', pick }
    await open()
    fireEvent.click(await screen.findByRole('button', { name: 'Add file' }))
    await waitFor(() => expect(pick).toHaveBeenCalledWith({ kind: 'addonFile', lang: 'en' }))
    const form = await screen.findByRole('dialog', { name: 'Add a LoRA file' })
    // The path is shown, not typed.
    expect(within(form).queryByLabelText('File path (.safetensors)')).toBeNull()
    expect(form.textContent).toContain('내 로라.safetensors')
    // The keyboard is in the form, so Escape closes it and not the library behind it.
    expect(form.contains(document.activeElement)).toBe(true)
    fireEvent.click(within(form).getByRole('button', { name: 'Add' }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/addons/import')?.body.path).toBe('C:\\Users\\김\\내 로라.safetensors'))
  })

  it('a cancelled picker opens nothing', async () => {
    const pick = vi.fn(async () => [])
    ;(globalThis as any).ovsDesktop = { shell: 'electron', pick }
    await open()
    fireEvent.click(await screen.findByRole('button', { name: 'Add file' }))
    await waitFor(() => expect(pick).toHaveBeenCalled())
    expect(screen.queryByRole('dialog', { name: 'Add a LoRA file' })).toBeNull()
  })
})

describe('Korean', () => {
  it('the badges and the switch read in Korean', async () => {
    useStudio.setState({ lang: 'ko' })
    render(<ModelStore onClose={() => undefined} />)
    fireEvent.click(await screen.findByRole('tab', { name: '애드온' }))
    const c = await cardOf('moody')
    expect(c.textContent).toContain('비상업적 사용만')
    expect(c.textContent).toContain('출처 표기 필요')
  })
})

describe('layout', () => {
  // L2: the Add-ons view spans the store's whole body, as Models does with its nav and cards (not the 180 px nav column).
  it('the add-ons body is one column across the dialog', async () => {
    await open()
    const body = (await screen.findAllByTestId('addon-card'))[0]!.closest('.store-body')!
    expect(body.classList.contains('store-body-single')).toBe(true)
    expect(body.querySelector(':scope > .addon-store')).toBeTruthy()
    const { existsSync, readFileSync } = await import('node:fs')
    const { dirname, join } = await import('node:path')
    let dir = process.cwd()
    while (!existsSync(join(dir, 'apps/studio/src/styles.css')) && dirname(dir) !== dir) dir = dirname(dir)
    const css = readFileSync(join(dir, 'apps/studio/src/styles.css'), 'utf8')
    expect(css).toMatch(/\.store-body\.store-body-single\s*\{[^}]*grid-template-columns:\s*1fr;/)
  })
})

describe('refusals', () => {
  // The fix wave's new refusal codes are said in the user's language, in English and Korean alike.
  it('every new code has words in both languages', async () => {
    const { addonRefusal } = await import('../src/panels/AddonStore')
    const { ApiError } = await import('../src/api')
    const { en } = await import('../src/i18n/en')
    const { ko } = await import('../src/i18n/ko')
    const generate = ['addonTwice', 'addonAgentFamily', 'addonAdultOff', 'addonUnpaired']
    const install = ['controlnetUnpaired', 'ipadapterNotVerified', 'agentFamily']
    for (const code of [...generate, ...install]) {
      const e = new ApiError(400, { code: 'AddonRefused', message: 'raw words', whyCode: code } as never)
      for (const m of [en, ko]) {
        const said = addonRefusal(e, m as never)
        expect(said, `${code}`).not.toBe('raw words')
        expect(said.length).toBeGreaterThan(5)
      }
    }
  })
})
