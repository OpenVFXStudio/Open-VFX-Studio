// Settings › Models: quality, how long models stay loaded, memory for waiting models, what is loaded now.
import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { ProjectBar } from '../src/panels/Layout'
import { useStudio } from '../src/store'

type Call = { method: string; url: string; body: any }
let calls: Call[]
let engine: any
let freeStatus = 200
let putStatus = 200

beforeEach(() => {
  localStorage.clear()
  calls = []
  freeStatus = 200
  putStatus = 200
  engine = {
    running: true,
    parts: [{ family: 'z-image-turbo', part: 'transformer', variant: 'bf16', place: 'gpu', gb: 12.25 }],
    vramFreeGb: 3,
    ramGb: 8,
  }
  vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
    const method = init?.method ?? 'GET'
    const body = init?.body ? JSON.parse(String(init.body)) : undefined
    calls.push({ method, url: String(url), body })
    const json = (v: unknown, status = 200) => new Response(JSON.stringify(v), { status })
    if (String(url).endsWith('/api/settings') && method === 'PUT' && putStatus !== 200) return json({ error: { code: 'Invalid', message: 'nope' } }, putStatus)
    if (String(url).endsWith('/api/settings')) return json({ modelQuality: 'balanced', engineIdleMinutes: 15, engineRamShare: 0.5 })
    if (String(url).endsWith('/api/models/engine/free')) {
      if (freeStatus === 409) engine = { ...engine, busy: true }
      if (freeStatus === 409) return json({ error: { code: 'Busy', message: 'A generation is running; free GPU memory when it ends.' } }, 409)
      engine = { running: false, parts: [] }
      return json({})
    }
    if (String(url).endsWith('/api/models/engine')) return json(engine)
    return json({ projects: [] })
  })
  useStudio.setState({ theme: 'system', language: 'system', lang: 'en', project: null })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ language: 'system', lang: 'en' })
})

const openModels = async (name = 'Models') => {
  fireEvent.click(screen.getByRole('menuitem', { name: name === 'Models' ? 'File' : '파일' }))
  fireEvent.click(screen.getByRole('menuitem', { name: /Settings|설정/ }))
  const dialog = screen.getByRole('dialog')
  fireEvent.click(within(dialog).getByRole('tab', { name }))
  return dialog
}

describe('Settings › Models', () => {
  it('toggles_show_adult_addons_with_a_put', async () => {
    render(<ProjectBar />)
    const dialog = await openModels()
    const box = (await within(dialog).findByRole('checkbox', { name: 'Show adult add-ons' })) as HTMLInputElement
    expect(box.checked).toBe(false)
    expect(within(dialog).getByText('Off by default. Add-ons made for adult content stay out of search and lists.')).toBeTruthy()
    fireEvent.click(box)
    await waitFor(() => expect(calls.filter((c) => c.method === 'PUT').at(-1)?.body).toEqual({ showAdultAddons: true }))
    await waitFor(() => expect(box.checked).toBe(true))
  })

  it('shows_quality_and_saves_a_change', async () => {
    render(<ProjectBar />)
    const dialog = await openModels()
    const group = await within(dialog).findByRole('radiogroup', { name: 'Quality' })
    await waitFor(() => expect((within(group).getByRole('radio', { name: /Balanced/ }) as HTMLInputElement).checked).toBe(true))
    fireEvent.click(within(group).getByRole('radio', { name: /Fastest/ }))
    await waitFor(() => expect(calls.find((c) => c.method === 'PUT')?.body).toEqual({ modelQuality: 'fastest' }))
    fireEvent.click(within(dialog).getByRole('radio', { name: 'Until OVS closes' }))
    await waitFor(() => expect(calls.filter((c) => c.method === 'PUT').at(-1)?.body).toEqual({ engineIdleMinutes: 0 }))
    fireEvent.click(within(dialog).getByRole('radio', { name: 'More' }))
    await waitFor(() => expect(calls.filter((c) => c.method === 'PUT').at(-1)?.body).toEqual({ engineRamShare: 0.75 }))
  })

  it('lists_loaded_parts_and_frees_them', async () => {
    render(<ProjectBar />)
    const dialog = await openModels()
    const row = await within(dialog).findByText('z-image-turbo')
    expect(row.closest('tr')!.textContent).toContain('bf16')
    expect(row.closest('tr')!.textContent).toContain('GPU')
    expect(row.closest('tr')!.textContent).toContain('12.3 GB')
    fireEvent.click(within(dialog).getByRole('button', { name: 'Free GPU memory' }))
    await waitFor(() => expect(calls.some((c) => c.method === 'POST' && c.url.endsWith('/api/models/engine/free'))).toBe(true))
    expect(await within(dialog).findByText('Nothing is loaded.')).toBeTruthy()
    expect((within(dialog).getByRole('button', { name: 'Free GPU memory' }) as HTMLButtonElement).disabled).toBe(true)
  })

  it('disables_free_while_busy_and_shows_the_line_on_a_409', async () => {
    engine = { ...engine, busy: true }
    render(<ProjectBar />)
    const dialog = await openModels()
    await within(dialog).findByText('z-image-turbo')
    expect((within(dialog).getByRole('button', { name: 'Free GPU memory' }) as HTMLButtonElement).disabled).toBe(true)
    expect(within(dialog).getByText('A generation is running.')).toBeTruthy()
  })

  it('says_refreshing_while_a_fresh_engine_takes_over', async () => {
    engine = { ...engine, busy: true, refreshing: true }
    render(<ProjectBar />)
    const dialog = await openModels()
    await within(dialog).findByText('z-image-turbo')
    expect(within(dialog).getByText('Starting a fresh engine after a pipeline and loading its models again.')).toBeTruthy()
    expect(within(dialog).queryByText('A generation is running.')).toBeNull()
  })

  it('free_stays_enabled_during_a_refresh', async () => {
    // A refresh is not a generation: the core stops the old or fresh engine for Free at once.
    engine = { ...engine, busy: true, refreshing: true }
    render(<ProjectBar />)
    const dialog = await openModels()
    await within(dialog).findByText('z-image-turbo')
    const button = within(dialog).getByRole('button', { name: 'Free GPU memory' }) as HTMLButtonElement
    expect(button.disabled).toBe(false)
    fireEvent.click(button)
    await waitFor(() => expect(calls.some((c) => c.method === 'POST' && c.url.endsWith('/api/models/engine/free'))).toBe(true))
    expect(await within(dialog).findByText('Nothing is loaded.')).toBeTruthy()
  })

  it('free_stays_enabled_during_a_refresh_with_nothing_loaded_yet', async () => {
    engine = { running: true, parts: [], busy: true, refreshing: true }
    render(<ProjectBar />)
    const dialog = await openModels()
    await within(dialog).findByText('Starting a fresh engine after a pipeline and loading its models again.')
    expect((within(dialog).getByRole('button', { name: 'Free GPU memory' }) as HTMLButtonElement).disabled).toBe(false)
  })

  it('table_headers_do_not_wrap', () => {
    // Korean headers (버전, 위치) wrapped one letter per line in a narrow column.
    let dir = process.cwd()
    while (!existsSync(join(dir, 'apps/studio/src/styles.css')) && dirname(dir) !== dir) dir = dirname(dir)
    const css = readFileSync(join(dir, 'apps/studio/src/styles.css'), 'utf8')
    const rule = [...css.matchAll(/(?:^|\n)\.settings-table th\s*\{([^}]*)\}/g)].map((x) => x[1]).join(';')
    expect(rule).toMatch(/white-space:\s*nowrap/)
  })

  it('a_409_Busy_answer_shows_the_line', async () => {
    freeStatus = 409
    render(<ProjectBar />)
    const dialog = await openModels()
    await within(dialog).findByText('z-image-turbo')
    fireEvent.click(within(dialog).getByRole('button', { name: 'Free GPU memory' }))
    expect(await within(dialog).findByText('A generation is running.')).toBeTruthy()
  })

  it('busy_follows_the_refreshed_engine_after_a_409', async () => {
    freeStatus = 409
    render(<ProjectBar />)
    const dialog = await openModels()
    await within(dialog).findByText('Image model')
    fireEvent.click(within(dialog).getByRole('button', { name: 'Free GPU memory' }))
    await within(dialog).findByText('A generation is running.')
    expect((within(dialog).getByRole('button', { name: 'Free GPU memory' }) as HTMLButtonElement).disabled).toBe(true)
    // the generation ends: the next refresh says so
    engine = { ...engine, busy: false }
    await waitFor(() => expect(within(dialog).queryByText('A generation is running.')).toBeNull(), { timeout: 5000 })
    expect((within(dialog).getByRole('button', { name: 'Free GPU memory' }) as HTMLButtonElement).disabled).toBe(false)
  }, 10000)

  it('a_failed_save_rolls_the_choice_back_and_says_so_by_the_controls', async () => {
    putStatus = 400
    render(<ProjectBar />)
    const dialog = await openModels()
    const group = await within(dialog).findByRole('radiogroup', { name: 'Quality' })
    await waitFor(() => expect((within(group).getByRole('radio', { name: /Balanced/ }) as HTMLInputElement).checked).toBe(true))
    fireEvent.click(within(group).getByRole('radio', { name: /Fastest/ }))
    expect(await within(dialog).findByText('Could not save that setting.')).toBeTruthy()
    expect((within(group).getByRole('radio', { name: /Balanced/ }) as HTMLInputElement).checked).toBe(true)
    expect((within(group).getByRole('radio', { name: /Fastest/ }) as HTMLInputElement).checked).toBe(false)
  })

  it('korean_has_every_string', async () => {
    useStudio.setState({ lang: 'ko' })
    render(<ProjectBar />)
    const dialog = await openModels('모델')
    expect(await within(dialog).findByRole('radiogroup', { name: '품질' })).toBeTruthy()
    expect(within(dialog).getByRole('button', { name: 'GPU 메모리 비우기' })).toBeTruthy()
    act(() => undefined)
  })
})
