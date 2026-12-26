// The public model collection in the library: an entry nobody tried on this kind of PC asks first, one that was taken
// back or has a newer version says so, and the list says when it needs a newer OVS.
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { ModelApprovals } from '../src/panels/ModelApprovals'
import { ModelStore } from '../src/panels/ModelStore'
import { useStudio } from '../src/store'
import { ConfirmDialog } from '../src/ui/ConfirmDialog'

const reasons = {
  gpu: { needGb: 4, haveGb: 32, name: 'RTX', fit: 'fits' }, ramGb: 64, disk: { needGb: 1, freeGb: 300, enough: true }, platform: 'windows-nvidia',
  platformStatus: 'untested', runner: null, gated: false, license: 'MIT', commercial: true, verified: true, remoteCode: false,
}
const run = { date: '2026-12-20', system: 'windows', card: 'RTX 5090', work: '10 s of speech', seconds: 2 }
const card = (id: string, status: string, collection: unknown) => ({
  id, name: id, summary: 'Does it.', kind: 'audio', capabilities: ['clean-sound'], runner: null, repo: null, sizeGb: 1, vramGb: 4, license: 'MIT', commercial: true,
  downloads: null, remoteCode: false, source: 'verified', verdict: { status, reasons }, collection,
})
let list: Record<string, unknown> | undefined
let cards: unknown[]
let calls: { method: string; url: string; body: unknown }[]
beforeEach(() => {
  calls = []
  list = { generated: '2026-12-20T00:00:00.000Z', at: 1, coming: false, leftOut: [] }
  cards = [
    card('Tried', 'installable', { build: { state: 'tried', tried: run, limits: 'Best with one voice.' }, page: 'https://example.org/p' }),
    card('Untried', 'installable', { build: { state: 'not-tried' } }),
    card('Old', 'ready', { build: { state: 'tried', tried: run }, newer: true }),
    card('Gone', 'ready', { withdrawn: { id: 'gone', why: 'It cuts words.' } }),
  ]
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    calls.push({ method: init?.method ?? 'GET', url: String(url), body: init?.body ? JSON.parse(init.body) : undefined })
    const body = String(url).startsWith('/api/models/store') ? { cards, list } : { id: 'j1', kind: 'install-model', label: 'x', state: 'queued', progress: 0, log: [] }
    return new Response(JSON.stringify(body), { status: 200 })
  })
  useStudio.setState({ lang: 'en', jobs: [], modelApprovals: [] })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})
const open = async (name: string) => {
  render(
    <>
      <ModelStore onClose={() => {}} />
      <ConfirmDialog />
    </>,
  )
  return (await screen.findByText(name)).closest('[data-testid=store-card]') as HTMLElement
}
const installs = () => calls.filter((c) => c.method === 'POST').map((c) => [c.url, c.body])

it("links to the makers' release where a model has no Hugging Face page", async () => {
  const page = 'https://github.com/acme/net/releases/tag/v1.2'
  cards = [{ ...card('Net', 'installable', { build: { state: 'tried', tried: run } }), releasePage: page }]
  const c = await open('Net')
  fireEvent.click(within(c).getByRole('button', { name: 'Details' }))
  expect((within(c).getByRole('link', { name: 'Model page' }) as HTMLAnchorElement).href).toBe(page)
})

it('shows the versions of its weights with the one this PC takes, and installs another on a click', async () => {
  const versions = [
    { id: 'int4', vramGb: 28, diskGb: 24, fits: false },
    { id: '4-bit', vramGb: 23, diskGb: 20, fits: true },
    { id: '2-bit', vramGb: 15, diskGb: 12, fits: true },
    { id: '1-bit', vramGb: 9, diskGb: 7, fits: true, untried: true },
  ]
  cards = [card('Speaker', 'installable', { build: { state: 'tried', tried: run, version: '4-bit', versions } })]
  const c = await open('Speaker')
  fireEvent.click(within(c).getByRole('button', { name: 'Details' }))
  const rows = within(within(c).getByTestId('store-versions')).getAllByRole('listitem')
  expect(rows.map((r) => [...r.children].map((x) => x.textContent!.replace(/\u00a0/g, ' ')))).toEqual([
    ['int4', '24 GB', 'Needs 28 GB GPU memory'],
    ['4-bit', '20 GB', 'For this PC'],
    ['2-bit', '12 GB', 'Runs on this PC', 'Install'],
    ['1-bit', '7 GB', 'Runs on this PC', 'Install'],
  ])
  fireEvent.click(within(rows[2]!).getByRole('button', { name: 'Install' }))
  await waitFor(() => expect(installs()).toEqual([['/api/models/Speaker/install', { version: '2-bit' }]]))
  // Nobody tried that one here: asked first, about that one.
  fireEvent.click(within(rows[3]!).getByRole('button', { name: 'Install' }))
  expect(installs()).toHaveLength(1)
  const ask = await screen.findByRole('alertdialog', { name: 'Install one nobody has tried here?' })
  fireEvent.click(within(ask).getByRole('button', { name: 'Install' }))
  await waitFor(() => expect(installs()[1]).toEqual(['/api/models/Speaker/install', { untried: true, version: '1-bit' }]))
})

it('says which version is installed, also when the card holds a better one', async () => {
  const versions = [
    { id: '4-bit', vramGb: 23, diskGb: 20, fits: true },
    { id: '2-bit', vramGb: 15, diskGb: 12, fits: true },
  ]
  cards = [card('Speaker', 'ready', { build: { state: 'tried', tried: run, version: '2-bit', versions } })]
  const c = await open('Speaker')
  fireEvent.click(within(c).getByRole('button', { name: 'Details' }))
  const rows = within(within(c).getByTestId('store-versions')).getAllByRole('listitem')
  expect(within(rows[1]!).getByText('Installed')).toBeTruthy()
  expect(within(rows[0]!).getByRole('button', { name: 'Install' })).toBeTruthy()
})

it('draws a long list a part at a time', async () => {
  cards = Array.from({ length: 100 }, (_, n) => card(`Model ${n}`, 'installable', { build: { state: 'tried', tried: run } }))
  await open('Model 0')
  const drawn = () => screen.getAllByTestId('store-card').length
  expect(drawn()).toBe(48)
  fireEvent.click(screen.getByRole('button', { name: 'Show more' }))
  expect(drawn()).toBe(96)
  fireEvent.click(screen.getByRole('button', { name: 'Show more' }))
  expect(drawn()).toBe(100)
  expect(screen.queryByRole('button', { name: 'Show more' })).toBeNull()
})

it('installs a tried entry at once and shows the record of its try under Details', async () => {
  const c = await open('Tried')
  expect(within(c).getByText('Verified')).toBeTruthy()
  fireEvent.click(within(c).getByRole('button', { name: 'Details' }))
  expect(within(c).getByText('Tried: 10 s of speech, 2 s (RTX 5090, Dec 20, 2026)')).toBeTruthy()
  expect(within(c).getByText('Best with one voice.')).toBeTruthy()
  expect((within(c).getByRole('link', { name: 'Its page' }) as HTMLAnchorElement).href).toBe('https://example.org/p')
  fireEvent.click(within(c).getByRole('button', { name: 'Install' }))
  await waitFor(() => expect(installs()).toEqual([['/api/models/Tried/install', {}]]))
})

it('asks before it installs one nobody tried here', async () => {
  const c = await open('Untried')
  expect(within(c).queryByText('Verified')).toBeNull()
  expect(within(c).getByText('Not tried on this kind of PC yet.')).toBeTruthy()
  fireEvent.click(within(c).getByRole('button', { name: 'Details' }))
  expect(within(c).queryByText('Checked by OVS')).toBeNull()
  fireEvent.click(within(c).getByRole('button', { name: 'Install' }))
  const ask = await screen.findByRole('alertdialog', { name: 'Install one nobody has tried here?' })
  expect(installs()).toEqual([])
  fireEvent.click(within(ask).getByRole('button', { name: 'Install' }))
  await waitFor(() => expect(installs()).toEqual([['/api/models/Untried/install', { untried: true }]]))
  await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull())
})

it('offers an update and says that one was taken back', async () => {
  const c = await open('Old')
  expect(within(c).getByText('A newer version is out.')).toBeTruthy()
  fireEvent.click(within(c).getByRole('button', { name: 'Update' }))
  await waitFor(() => expect(installs()).toEqual([['/api/models/Old/install', { update: true }]]))
  const gone = screen.getByText('Gone').closest('[data-testid=store-card]') as HTMLElement
  expect(within(gone).getByText('Taken back by OVS: It cuts words.')).toBeTruthy()
  expect(within(gone).queryByRole('button', { name: 'Update' })).toBeNull()
  expect(within(gone).queryByText('Verified')).toBeNull()
  // Removing one asks first, as for every model.
  fireEvent.click(within(gone).getByRole('button', { name: 'Remove' }))
  const ask = await screen.findByRole('dialog', { name: "Remove Gone from this computer? OVS took it back, so it can't be installed again." })
  expect(calls.some((c) => c.method === 'DELETE')).toBe(false)
  fireEvent.click(within(ask).getByRole('button', { name: 'Remove' }))
  await waitFor(() => expect(calls.some((c) => c.method === 'DELETE' && c.url === '/api/models/Gone')).toBe(true))
})

it('says the age of the list, what a newer OVS would add, and looks again while a list is coming', async () => {
  list = { ...list, leftOut: [{ id: 'x' }, { id: 'y' }] }
  await open('Tried')
  expect(screen.getByText('List from Dec 20, 2026')).toBeTruthy()
  expect(screen.getByText('2 more models need a newer Open VFX Studio.')).toBeTruthy()
  cleanup()
  list = { ...list, needsNewer: true, coming: true }
  calls = []
  await open('Tried')
  expect(screen.getByText('New models need a newer Open VFX Studio. The ones here go on working.')).toBeTruthy()
  list = { ...list, coming: false }
  await waitFor(() => expect(calls.length).toBe(2), { timeout: 4000 })
})

it('offers Refresh only where there is a list, and says in plain words when it cannot be reached', async () => {
  list = undefined
  await open('Tried')
  expect(screen.queryByRole('button', { name: 'Refresh' })).toBeNull()
  cleanup()
  list = { generated: null, at: 1, coming: false, leftOut: [] }
  await open('Tried')
  const answer = globalThis.fetch
  vi.stubGlobal('fetch', (url: string, init?: RequestInit) =>
    url.endsWith('/registry/refresh') ? Promise.resolve(new Response(JSON.stringify({ error: { code: 'RegistryUnavailable', message: 'x' } }), { status: 502 })) : answer(url, init),
  )
  calls = []
  fireEvent.click(screen.getByRole('button', { name: 'Refresh' }))
  await waitFor(() => expect(useStudio.getState().toast).toBe('The list could not be updated. The one here stays.'))
  // What it learned (a newer OVS is needed) shows.
  await waitFor(() => expect(calls.some((c) => c.url.startsWith('/api/models/store'))).toBe(true))
})

it("an agent's request for an untried one says so", () => {
  useStudio.setState({ modelApprovals: [{ id: 'a', kind: 'untried', repo: 'ovs.x', name: 'X', sizeGb: 1, remoteCode: false, client: 'Agent', at: 1 }] })
  render(<ModelApprovals />)
  expect(screen.getByText(/wants to install X \(1\sGB\)\. Nobody has tried it on this kind of PC yet\./)).toBeTruthy()
})

it('asks before Remove of an entry with a newer version as for every model', async () => {
  fireEvent.click(within(await open('Old')).getByRole('button', { name: 'Remove' }))
  expect(await screen.findByRole('dialog', { name: 'Remove Old from this computer?' })).toBeTruthy()
})
