// An agent asked to install a model OVS has not verified: the user answers under the title bar.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { ModelApprovals } from '../src/panels/ModelApprovals'
import { useStudio } from '../src/store'

type Call = { method: string; url: string; body: any }
let calls: Call[] = []

const sam = { id: 'a1', repo: 'facebook/sam2.1-hiera-large', name: 'sam2.1-hiera-large', sizeGb: 0.9, remoteCode: false, client: 'claude', at: 0 }
const birefnet = { ...sam, id: 'a2', repo: 'ZhengPeng7/BiRefNet', name: 'BiRefNet', remoteCode: true }

beforeEach(() => {
  calls = []
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    calls.push({ method: init?.method ?? 'GET', url: String(url), body: init?.body ? JSON.parse(init.body) : undefined })
    const body = init?.body ? JSON.parse(init.body) : {}
    return new Response(JSON.stringify(body.approve ? { id: 'j1', kind: 'install-model' } : { declined: true }), { status: 200 })
  })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ modelApprovals: [], tab: 'media' })
})

/** Opens every request card: what it downloads, its licence and its code are under Show more (펼치기). */
const openAll = () => {
  for (const b of [...screen.queryAllByRole('button', { name: 'Show more' }), ...screen.queryAllByRole('button', { name: '펼치기' })]) fireEvent.click(b)
}

describe('ModelApprovals', () => {
  it('shows nothing when no agent asked', () => {
    render(<ModelApprovals />)
    openAll()
    expect(screen.queryByRole('region', { name: 'Model install requests' })).toBeNull()
  })

  it('says who asked for what and that OVS did not verify it', () => {
    useStudio.setState({ modelApprovals: [sam] })
    render(<ModelApprovals />)
    openAll()
    const r = screen.getByRole('region', { name: 'Model install requests' })
    expect(r.textContent).toContain('Claude wants to install sam2.1-hiera-large (900\u00a0MB, not verified by OVS)')
    expect(r.textContent).not.toContain('runs code')
    // A question for the user, not an error: it is marked as one (amber), not like a crash (red).
    expect(r.classList.contains('ask')).toBe(true)
  })

  it('an npm package for scenes: who asks, which version, who published it, what comes along and where its code runs', async () => {
    const pkg = { id: 'p1', kind: 'scenePackage' as const, repo: 'pixi.js', name: 'pixi.js 8.24.0', sizeGb: 0, remoteCode: false, client: 'claude', at: 0, package: { publisher: 'goodboy', along: 11 } }
    useStudio.setState({ modelApprovals: [pkg] })
    render(<ModelApprovals />)
    openAll()
    const r = screen.getByRole('region', { name: 'Model install requests' })
    expect(r.textContent).toContain("Claude wants to install the npm package pixi.js 8.24.0 for this project's scenes.")
    expect(r.textContent).toContain('Published by goodboy. 11 more packages come with it.')
    expect(r.textContent).toContain('Its code runs only inside your scenes.')
    expect(r.textContent).not.toContain('GB')
    fireEvent.click(screen.getByRole('button', { name: 'Install' }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/models/approvals/p1')?.body).toEqual({ approve: true }))
  })

  it('warns when the model runs code from its download', () => {
    useStudio.setState({ modelApprovals: [birefnet] })
    render(<ModelApprovals />)
    openAll()
    expect(screen.getByRole('region', { name: 'Model install requests' }).textContent).toContain('It runs code from its download on this computer.')
  })

  it('Always allow turns the setting on and answers every request that waits', async () => {
    useStudio.setState({ modelApprovals: [sam, birefnet] })
    render(<ModelApprovals />)
    fireEvent.click(screen.getAllByRole('button', { name: 'Always allow' })[0]!)
    await waitFor(() => expect(useStudio.getState().modelApprovals).toEqual([]))
    expect(calls.map((c) => [c.method, c.url, c.body])).toEqual([
      ['PUT', '/api/settings', { installWithoutAsking: true }],
      ['POST', '/api/models/approvals/a1', { approve: true }],
      ['POST', '/api/models/approvals/a2', { approve: true }],
    ])
  })

  it('installs on yes and shows Jobs', async () => {
    useStudio.setState({ modelApprovals: [sam] })
    render(<ModelApprovals />)
    openAll()
    fireEvent.click(screen.getByRole('button', { name: 'Install' }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/models/approvals/a1')?.body).toEqual({ approve: true }))
    await waitFor(() => expect(useStudio.getState().tab).toBe('jobs'))
  })

  it('declines', async () => {
    useStudio.setState({ modelApprovals: [sam] })
    render(<ModelApprovals />)
    openAll()
    fireEvent.click(screen.getByRole('button', { name: "Don't install" }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/models/approvals/a1')?.body).toEqual({ approve: false }))
  })

  it('shows what an agent-made model will download and its code before the user allows it', async () => {
    const adapter = ['def generate(inputs, out, report):', '    return {"kind": "audio", "files": []}', ''].join('\n')
    const made = {
      ...sam, id: 'a3', kind: 'agentModel' as const, name: 'MusicGen small', sizeGb: 2,
      agent: {
        model: 'musicgen-small', name: 'MusicGen small', totalGb: 5.5, envGb: 3.5, packages: ['transformers>=4.40', 'scipy'], torch: 'default',
        license: 'cc-by-nc-4.0', commercial: false, adapter,
        files: [{ repo: 'facebook/musicgen-small', path: 'config.json', gb: 0.000001 }, { repo: 'facebook/musicgen-small', path: 'model.safetensors', gb: 2.0 }],
      },
    }
    useStudio.setState({ modelApprovals: [made] })
    render(<ModelApprovals />)
    openAll()
    const r = screen.getByRole('region', { name: 'Model install requests' })
    expect(r.textContent).toContain('Claude made MusicGen small run on this computer (5.5\u00a0GB to download).')
    expect(r.textContent).toContain('It runs code Claude wrote.')
    expect(r.textContent).toContain('Licence: cc-by-nc-4.0 · not for commercial use')
    fireEvent.click(screen.getByText('What it downloads (2 files, 5.5 GB)'))
    expect(r.textContent).toContain('Python packages · 3.5\u00a0GB')
    expect(r.textContent).toContain('facebook/musicgen-small/model.safetensors')
    expect(r.textContent).toContain('facebook/musicgen-small/model.safetensors · 2.0\u00a0GB')
    expect(r.textContent).toContain('facebook/musicgen-small/config.json · < 1 MB')
    expect(r.textContent).toContain('transformers>=4.40, scipy')
    fireEvent.click(screen.getByText('Show code'))
    expect(r.querySelector('pre')?.textContent).toBe(adapter)
    fireEvent.click(screen.getByRole('button', { name: 'Allow' }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/models/approvals/a3')?.body).toEqual({ approve: true }))
  })

  const addon = {
    ...sam, id: 'a5', kind: 'addon' as const, repo: 'o/moody', name: 'moody', sizeGb: 0,
    addon: {
      id: 'hf--o--moody', name: 'moody', kind: 'lora' as const, label: { use: 'nonCommercial' as const, credit: true }, licence: 'cc-by-nc-4.0',
      bytes: 170_000_000, page: 'https://huggingface.co/o/moody', preview: '/api/addons/hf/preview?repo=o%2Fmoody', adult: false, gated: false,
      family: 'sdxl', files: ['moody.safetensors'],
    },
  }

  it('an add-on: who asks, the preview picture, the badge, the size and the page; Install is the user\'s yes', async () => {
    vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
      calls.push({ method: init?.method ?? 'GET', url: String(url), body: init?.body ? JSON.parse(init.body) : undefined })
      if (String(url).startsWith('/api/addons/hf/preview')) return new Response(new Blob(['png']), { status: 200 })
      return new Response(JSON.stringify({ id: 'j1' }), { status: 200 })
    })
    ;(URL as any).createObjectURL = vi.fn(() => 'blob:p')
    ;(URL as any).revokeObjectURL = vi.fn()
    useStudio.setState({ modelApprovals: [addon] })
    const { unmount } = render(<ModelApprovals />)
    openAll()
    const r = screen.getByRole('region', { name: 'Model install requests' })
    expect(r.textContent).toContain('Claude wants to install the LoRA moody (170\u00a0MB).')
    expect(r.textContent).toContain('Non-commercial')
    expect(r.textContent).toContain('Credit required')
    expect(r.textContent).not.toContain('Adult')
    expect((within(r).getByRole('link', { name: 'Source' }) as HTMLAnchorElement).href).toBe('https://huggingface.co/o/moody')
    await waitFor(() => expect(r.querySelector('img')?.getAttribute('src')).toBe('blob:p'))
    fireEvent.click(screen.getByRole('button', { name: 'Install' }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/models/approvals/a5')?.body).toEqual({ approve: true }))
    unmount()
    expect((URL as any).revokeObjectURL).toHaveBeenCalledWith('blob:p')
  })

  it('an add-on shows its licence (name when known, else id) and the files it would download', () => {
    const show = (extra: object) => {
      useStudio.setState({ modelApprovals: [{ ...addon, addon: { ...addon.addon, preview: undefined, ...extra } }] })
      const v = render(<ModelApprovals />)
      openAll()
      return v
    }
    const text = () => document.body.textContent ?? ''
    let v = show({})
    expect(text()).toContain('cc-by-nc-4.0')
    expect(text()).toContain('moody.safetensors')
    expect(text()).not.toContain('more')
    v.unmount()
    v = show({ licenceName: 'CC BY-NC 4.0', files: ['a.safetensors', 'b.safetensors', 'c.safetensors', 'd.safetensors'] })
    expect(text()).toContain('CC BY-NC 4.0')
    expect(text()).not.toContain('cc-by-nc-4.0')
    expect(text()).toContain('d.safetensors')
    expect(text()).not.toContain('more')
    v.unmount()
    v = show({ files: ['a.safetensors', 'b.safetensors', 'c.safetensors', 'd.safetensors', 'e.safetensors', 'f.safetensors'] })
    expect(text()).toContain('a.safetensors, b.safetensors, c.safetensors')
    expect(text()).not.toContain('d.safetensors')
    expect(text()).toContain('+3 more')
    v.unmount()
    useStudio.setState({ lang: 'ko' })
    try {
      show({ files: ['a.safetensors', 'b.safetensors', 'c.safetensors', 'd.safetensors', 'e.safetensors'] })
      expect(text()).toContain('+2개 더')
    } finally {
      useStudio.setState({ lang: 'en' })
    }
  })

  it('an adult add-on says so; a gated one says it needs the account', () => {
    useStudio.setState({ modelApprovals: [{ ...addon, addon: { ...addon.addon, adult: true, gated: true, preview: undefined } }] })
    render(<ModelApprovals />)
    openAll()
    const t = screen.getByRole('region', { name: 'Model install requests' }).textContent
    expect(t).toContain('Adult content')
    expect(t).toContain('Gated on Hugging Face')
  })

  const familyPy = ['def build(parts, files):', '    return parts', 'def run(pipe, inputs, out, report):', '    return {}', ''].join('\n')
  const family = {
    ...sam, id: 'a4', kind: 'agentFamily' as const, repo: 'acme/tiny-dit', name: 'Tiny DiT', sizeGb: 2.2,
    agent: {
      model: 'tiny-dit', name: 'Tiny DiT', totalGb: 2.2, envGb: 0, packages: ['diffusers>=0.43'], torch: 'default',
      license: 'apache-2.0', commercial: true, adapter: familyPy, code: true,
      files: [{ repo: 'acme/tiny-dit', path: 'transformer/diffusion_pytorch_model.safetensors', gb: 2.0 }, { repo: 'acme/tiny-dit', path: 'vae/diffusion_pytorch_model.safetensors', gb: 0.2 }],
    },
  }

  it('an agent-made family: its code runs in the OVS engine, with what it downloads, its packages and licence', async () => {
    useStudio.setState({ modelApprovals: [family] })
    render(<ModelApprovals />)
    openAll()
    const r = screen.getByRole('region', { name: 'Model install requests' })
    expect(r.textContent).toContain('Claude made Tiny DiT run on this computer (2.2\u00a0GB to download).')
    expect(r.textContent).toContain('Runs its own code in the OVS engine.')
    expect(r.textContent).not.toContain('It runs code Claude wrote.')
    expect(r.textContent).toContain('Licence: apache-2.0 · commercial use allowed')
    fireEvent.click(screen.getByText('What it downloads (2 files, 2.2 GB)'))
    expect(r.textContent).toContain('acme/tiny-dit/vae/diffusion_pytorch_model.safetensors · 200\u00a0MB')
    expect(r.textContent).not.toContain('Python packages · ')
    expect(r.textContent).toContain('Python packages: diffusers>=0.43')
    fireEvent.click(screen.getByText('Show code'))
    expect(r.querySelector('pre')?.textContent).toBe(familyPy)
    fireEvent.click(screen.getByRole('button', { name: 'Allow' }))
    await waitFor(() => expect(calls.find((c) => c.url === '/api/models/approvals/a4')?.body).toEqual({ approve: true }))
  })

  it('an agent-made family in Korean', () => {
    useStudio.setState({ lang: 'ko', modelApprovals: [family] })
    try {
      render(<ModelApprovals />)
      openAll()
      expect(screen.getByRole('region', { name: '모델 설치 요청' }).textContent).toContain('OVS 엔진 안에서 자체 코드를 실행해요.')
    } finally {
      useStudio.setState({ lang: 'en' })
    }
  })

  it('says which version the agent asked for', () => {
    useStudio.setState({ modelApprovals: [{ ...sam, kind: 'hf' as const, version: 'q4' }] })
    render(<ModelApprovals />)
    openAll()
    expect(screen.getByRole('region', { name: 'Model install requests' }).textContent).toContain('Version: Q4')
  })
})
