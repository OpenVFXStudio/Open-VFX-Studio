// Settings › Styles (spec 2026-12-11-styles-design.md, Studio): the list (the first look picture or the name's initial,
// name, description, newest version), a style opened in place (its document as text with headings, the pictures, the
// needs with what this PC has, the versions with each change and who made it), Rename, Delete (asks first), Export…
// and Import… (the system pickers in the desktop app, a typed path elsewhere; a taken name offers "<name> (2)"), the
// pinned style ("Used by this project · version N" with Update to version M; Rename, Export…, Stop using and Delete… in ⋯), and the toast when an agent changed the styles.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { ProjectBar, Toast } from '../src/panels/Layout'
import { openSettings } from '../src/panels/SettingsDialog'
import { ConfirmDialog } from '../src/ui/ConfirmDialog'
import { en } from '../src/i18n/en'
import { ko } from '../src/i18n/ko'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

const HUMAN = { kind: 'human', name: 'user' }

const PLAIN = {
  id: 'plain-explainer',
  name: 'Plain explainer',
  version: 2,
  description: 'Cartoon explainers, one sentence one scene.',
  look: 'aaa.png',
  change: 'Warmer colours',
  at: '2026-12-11T10:00:00Z',
}
const NOIR = { id: 'noir', name: 'Noir', version: 1, description: 'Black and white, hard light.', look: null, change: 'Made from project Night', at: '2026-12-10T09:00:00Z' }

const VERSIONS = [
  { version: 1, change: 'Made from project Chips', at: '2026-12-09T08:00:00Z', by: HUMAN },
  { version: 2, change: 'Warmer colours', at: '2026-12-11T10:00:00Z', by: { kind: 'agent', name: 'Claude' } },
]
const fullPlain = (version: number) => ({
  ...PLAIN,
  version,
  change: VERSIONS[version - 1]!.change,
  doc:
    version === 2
      ? '# Plain explainer\n\n## Look\nFlat warm colours, thick lines.\n\n- One sentence, one scene.\n- A recap at the end.\n\n<script>alert(1)</script>\n'
      : '## Look\nCool colours.\n',
  words: { frame: 'flat cartoon' },
  refs: [
    { file: 'aaa.png', sha256: 'aaa', kind: 'look', label: 'Look test' },
    { file: 'bbb.jpg', sha256: 'bbb', kind: 'cast', label: 'Host' },
  ],
  needs: {
    models: [
      { id: 'z-image-turbo', name: 'Z-Image Turbo', why: 'the pictures' },
      { name: 'MiniMax H3', why: 'the clips' },
    ],
    looks: [{ name: 'Plain', why: 'every picture' }],
    techniques: [{ name: 'Paper zoom', what: 'a slow push in' }],
    voices: [{ name: 'Narrator', what: 'calm and warm' }],
  },
  by: VERSIONS[version - 1]!.by,
  versions: VERSIONS,
  have: {
    models: [
      { name: 'Z-Image Turbo', installed: true },
      { name: 'MiniMax H3', installed: false },
    ],
    looks: [{ name: 'Plain', have: true }],
    techniques: [{ name: 'Paper zoom', have: false }],
  },
})

type Reply = { status: number; body: unknown }
let calls: { method: string; url: string; body: any }[] = []
let styles: unknown[] = []
let pin: unknown = null
let renameReplies: Reply[] = []
let importReplies: Reply[] = []
let exportReplies: Reply[] = []
let stylesFail = false
let noirUnreadable = false
const posts = (url: string) => calls.filter((c) => c.method !== 'GET' && c.url === url)
const gets = (url: string) => calls.filter((c) => c.method === 'GET' && c.url === url)

beforeEach(() => {
  calls = []
  styles = [PLAIN, NOIR]
  pin = { id: 'plain-explainer', name: 'Plain explainer', version: 1, updateAvailable: true, deleted: false }
  renameReplies = []
  importReplies = []
  exportReplies = []
  stylesFail = false
  noirUnreadable = false
  ;(URL as any).createObjectURL = vi.fn(() => 'blob:picture')
  ;(URL as any).revokeObjectURL = vi.fn()
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const u = String(url)
    const method = init?.method ?? 'GET'
    calls.push({ method, url: u, body: init?.body ? JSON.parse(init.body) : undefined })
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    const reply = (r: Reply) => new Response(JSON.stringify(r.body), { status: r.status })
    if (u === '/api/styles' && method === 'GET') return stylesFail ? reply({ status: 500, body: { error: { code: 'Internal', message: 'down' } } }) : ok({ styles, pin })
    if (/^\/api\/styles\/[^/]+\/ref\//.test(u)) return new Response(new Blob(['png']), { status: 200 })
    let mm = /^\/api\/styles\/plain-explainer(?:\?version=(\d+))?$/.exec(u)
    if (mm && method === 'GET') return ok(fullPlain(Number(mm[1] ?? 2)))
    if ((mm = /^\/api\/styles\/noir$/.exec(u)) && method === 'GET' && noirUnreadable) return ok({ id: 'noir' })
    if ((mm = /^\/api\/styles\/noir$/.exec(u)) && method === 'GET')
      return ok({ ...NOIR, doc: 'Night.', words: {}, refs: [], needs: { models: [], looks: [], techniques: [], voices: [] }, versions: [{ version: 1, change: NOIR.change, at: NOIR.at }], have: { models: [], looks: [], techniques: [] } })
    if (/^\/api\/styles\/[^/]+\/rename$/.test(u)) {
      const r = renameReplies.shift()
      return r ? reply(r) : ok({ ...PLAIN, name: calls.at(-1)!.body.name })
    }
    if (/^\/api\/styles\/[^/]+\/export$/.test(u)) {
      const r = exportReplies.shift()
      return r ? reply(r) : ok({ path: calls.at(-1)!.body.path })
    }
    if (u === '/api/styles/import') {
      const r = importReplies.shift()
      return r ? reply(r) : ok({ ...NOIR, id: 'noir-2', name: calls.at(-1)!.body.name ?? 'Noir' })
    }
    if (/^\/api\/styles\/[^/]+\/use$/.test(u)) return ok({ pin: { ...(pin as object), version: 2, updateAvailable: false } })
    if (u === '/api/styles/stop-using') return ok({ pin: null })
    if (u.startsWith('/api/styles/') && method === 'DELETE') return ok({ removed: u.split('/').at(-1) })
    if (u === '/api/session') return ok({ mediaToken: 'mt' })
    // The studio's side reads (refreshSide).
    if (u === '/api/jobs') return ok({ jobs: [] })
    if (u === '/api/comments') return ok({ comments: [] })
    if (u.startsWith('/api/history')) return ok({ entries: [], runs: [] })
    if (u === '/api/agents') return ok({ agents: [] })
    if (u === '/api/models') return ok([])
    if (u === '/api/looks' || u === '/api/techniques' || u === '/api/addons') return ok([])
    if (u.endsWith('/api/settings')) return ok({ modelQuality: 'balanced', engineIdleMinutes: 15, engineRamShare: 0.5 })
    if (u.endsWith('/api/models/engine')) return ok({ running: false, parts: [] })
    return ok({ projects: [] })
  })
  const fx = buildFixture()
  useStudio.setState({
    project: { ...fx.project, stylePin: { id: 'plain-explainer', version: 1 } } as never,
    dir: 'C:/Users/me/내 프로젝트',
    sequences: fx.sequences,
    currentSequence: fx.seqId,
    jobs: [],
    lang: 'en',
    theme: 'system',
    language: 'system',
    toast: null,
    toastAbout: null,
    confirm: null,
    styles: null,
  })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  delete (window as any).ovsDesktop
})

const mount = () =>
  render(
    <>
      <ProjectBar />
      <ConfirmDialog />
      <Toast />
    </>,
  )
/** Settings › Styles, its list once read. */
const open = async () => {
  mount()
  act(() => openSettings('styles'))
  const dialog = screen.getAllByRole('dialog')[0]!
  const list = await within(dialog).findByRole('list', { name: 'Styles' })
  await waitFor(() => expect(within(list).getAllByRole('listitem', { name: /./ })).toHaveLength(2))
  return { dialog, list }
}
const row = (list: HTMLElement, name: string) => within(list).getByRole('listitem', { name })
/** Opens a card's ⋯ menu. */
const moreMenu = (list: HTMLElement, name: string) => {
  fireEvent.click(within(row(list, name)).getByRole('button', { name: `More for ${name}` }))
  return screen.getByRole('menu', { name: `More for ${name}` })
}
/** Opens a style in place and waits for its document. */
const openStyle = async (list: HTMLElement, name: string) => {
  fireEvent.click(within(row(list, name)).getByRole('button', { name, expanded: false }))
  return within(row(list, name)).findByRole('region', { name: `The style ${name}` })
}

describe('Settings › Styles', () => {
  it('is the section after Models; lists each style with its look picture or initial, name, description and version', async () => {
    const { dialog, list } = await open()
    const tabs = within(dialog).getAllByRole('tab').map((t) => t.textContent)
    expect(tabs.indexOf('Styles')).toBe(tabs.indexOf('Models') + 1)
    expect(within(dialog).getByRole('tab', { name: 'Styles' }).getAttribute('aria-selected')).toBe('true')
    const plain = row(list, 'Plain explainer')
    expect(plain.textContent).toContain('Cartoon explainers, one sentence one scene.')
    expect(row(list, 'Noir').textContent).toContain('Version 1')
    // The first look picture, small, fetched with the API token; else the name's initial on glass.
    await waitFor(() => expect(plain.querySelector('.style-thumb img')).toBeTruthy())
    expect(gets('/api/styles/plain-explainer/ref/aaa.png?max=160')).toHaveLength(1)
    expect(row(list, 'Noir').querySelector('.style-thumb')!.textContent).toBe('N')
    expect(within(dialog).getByRole('button', { name: 'Import…' })).toBeTruthy()
  })

  it('opening a style shows its document as text with headings, its pictures, its needs and its versions', async () => {
    const { list } = await open()
    const view = await openStyle(list, 'Plain explainer')
    await waitFor(() => expect(gets('/api/styles/plain-explainer')).toHaveLength(1))
    const doc = within(view).getByRole('document', { name: 'Document' })
    expect(within(doc).getByRole('heading', { level: 2, name: 'Look' })).toBeTruthy()
    expect(within(doc).getAllByRole('listitem').map((li) => li.textContent)).toEqual(['One sentence, one scene.', 'A recap at the end.'])
    // Nothing in a style is HTML: a script is words on the page.
    expect(doc.textContent).toContain('<script>alert(1)</script>')
    expect(doc.querySelector('script')).toBeNull()
    // The pictures, each with its label.
    const pictures = within(view).getByRole('list', { name: 'Pictures' })
    await waitFor(() => expect(within(pictures).getAllByRole('img').map((i) => i.getAttribute('alt'))).toEqual(['Look test', 'Host']))
    // The needs, with what this PC has.
    const needs = within(view).getByRole('list', { name: 'What it needs' })
    const need = (name: string) => within(needs).getByText(name).closest('li')!.textContent
    expect(need('Z-Image Turbo')).toContain('On this PC')
    expect(need('MiniMax H3')).toContain('Not on this PC')
    expect(need('Plain')).toContain('On this PC')
    expect(need('Paper zoom')).toContain('Not on this PC')
    expect(need('Narrator')).toContain('calm and warm')
    // The versions, newest first, each with its change and who made it.
    const versions = within(view).getByRole('radiogroup', { name: 'Version' })
    const radios = within(versions).getAllByRole('radio')
    expect(radios.map((r) => r.closest('label')!.textContent)).toEqual([expect.stringContaining('Warmer colours'), expect.stringContaining('Made from project Chips')])
    expect(radios[0]!.closest('label')!.textContent).toContain('Claude')
    expect(radios[1]!.closest('label')!.textContent).toContain('You')
    expect((radios[0] as HTMLInputElement).checked).toBe(true)
    // An older version is read when chosen, and shown in its place.
    fireEvent.click(radios[1]!)
    await waitFor(() => expect(gets('/api/styles/plain-explainer?version=1')).toHaveLength(1))
    await waitFor(() => expect(within(view).getByRole('document', { name: 'Document' }).textContent).toContain('Cool colours.'))
  })

  it('a style that cannot be read says so once', async () => {
    noirUnreadable = true
    const { list } = await open()
    fireEvent.click(within(row(list, 'Noir')).getByRole('button', { name: 'Noir', expanded: false }))
    const said = await within(row(list, 'Noir')).findByText(/Couldn’t read the style/)
    expect(said.textContent).toBe(`Couldn’t read the style. ${en.errors.general} Details`)
    fireEvent.click(within(said).getByRole('button', { name: 'Details' }))
    expect(said.textContent).toContain('noir')
  })

  it('Rename edits the name in place; a taken name is said; Delete asks first', async () => {
    renameReplies = [{ status: 409, body: { error: { code: 'StyleExists', message: 'taken', style: 'noir', name: 'Noir', version: 1, whyCode: 'styleExists' } } }]
    const { list } = await open()
    const plain = () => row(list, 'Plain explainer')
    fireEvent.click(within(moreMenu(list, 'Plain explainer')).getByRole('menuitem', { name: 'Rename' }))
    const box = within(plain()).getByRole('textbox', { name: 'Name' }) as HTMLInputElement
    expect(document.activeElement).toBe(box)
    fireEvent.change(box, { target: { value: 'noir' } })
    fireEvent.keyDown(box, { key: 'Enter' })
    await waitFor(() => expect(posts('/api/styles/plain-explainer/rename')[0]?.body).toEqual({ name: 'noir', actor: HUMAN }))
    expect(await within(plain()).findByText('There is already a style named Noir.')).toBeTruthy()
    fireEvent.change(box, { target: { value: '쉬운 설명' } })
    fireEvent.click(within(plain()).getByRole('button', { name: 'Save' }))
    await waitFor(() => expect(posts('/api/styles/plain-explainer/rename')[1]?.body).toEqual({ name: '쉬운 설명', actor: HUMAN }))
    await waitFor(() => expect(within(plain()).queryByRole('textbox')).toBeNull())
    fireEvent.click(within(moreMenu(list, 'Plain explainer')).getByRole('menuitem', { name: 'Delete…' }))
    const ask = await screen.findByRole('dialog', { name: /Delete the style Plain explainer/ })
    expect(calls.some((c) => c.method === 'DELETE')).toBe(false)
    const yes = within(ask).getByRole('button', { name: 'Delete' })
    expect(yes.className).toContain('danger')
    fireEvent.click(yes)
    await waitFor(() => expect(calls.find((c) => c.method === 'DELETE')).toEqual({ method: 'DELETE', url: '/api/styles/plain-explainer', body: { actor: HUMAN } }))
  })

  it('Export… (in ⋯) saves the newest version through the system save dialog', async () => {
    const pick = vi.fn(async () => ['C:\\Users\\me\\내 스타일\\Plain explainer.ovsstyle'])
    ;(window as any).ovsDesktop = { shell: 'electron', pick }
    const { list } = await open()
    fireEvent.click(within(moreMenu(list, 'Plain explainer')).getByRole('menuitem', { name: 'Export…' }))
    await waitFor(() => expect(pick).toHaveBeenCalledWith({ kind: 'styleTo', defaultPath: 'Plain explainer.ovsstyle', lang: 'en' }))
    await waitFor(() =>
      expect(posts('/api/styles/plain-explainer/export')[0]?.body).toEqual({ path: 'C:\\Users\\me\\내 스타일\\Plain explainer.ovsstyle', version: 2, actor: HUMAN }),
    )
    expect(await screen.findByText('Exported Plain explainer (version 2) to C:\\Users\\me\\내 스타일\\Plain explainer.ovsstyle.')).toBeTruthy()
    // A file that is there already is said; nothing is overwritten.
    exportReplies = [{ status: 409, body: { error: { code: 'Exists', message: 'there', path: 'C:\\x.ovsstyle', whyCode: 'exists' } } }]
    fireEvent.click(within(moreMenu(list, 'Plain explainer')).getByRole('menuitem', { name: 'Export…' }))
    expect(await screen.findByText('There is a file at C:\\x.ovsstyle already. Choose another name.')).toBeTruthy()
  })

  it('Import… opens a .ovsstyle file; a taken name offers "<name> (2)"', async () => {
    const pick = vi.fn(async () => ['D:\\공유 폴더\\Plain explainer.ovsstyle'])
    ;(window as any).ovsDesktop = { shell: 'electron', pick }
    importReplies = [{ status: 409, body: { error: { code: 'StyleExists', message: 'taken', style: 'plain-explainer', name: 'Plain explainer', version: 2, next: 'Plain explainer (2)' } } }]
    const { dialog } = await open()
    fireEvent.click(within(dialog).getByRole('button', { name: 'Import…' }))
    await waitFor(() => expect(pick).toHaveBeenCalledWith({ kind: 'styleFile', lang: 'en' }))
    await waitFor(() => expect(posts('/api/styles/import')[0]?.body).toEqual({ path: 'D:\\공유 폴더\\Plain explainer.ovsstyle', actor: HUMAN }))
    const ask = await screen.findByRole('dialog', { name: 'There is already a style named Plain explainer. Import this one as Plain explainer (2)?' })
    fireEvent.click(within(ask).getByRole('button', { name: 'Import as Plain explainer (2)' }))
    await waitFor(() =>
      expect(posts('/api/styles/import')[1]?.body).toEqual({ path: 'D:\\공유 폴더\\Plain explainer.ovsstyle', name: 'Plain explainer (2)', actor: HUMAN }),
    )
    expect(await screen.findByText('Imported the style Plain explainer (2).')).toBeTruthy()
  })

  it('outside the desktop app, Import… asks for the file’s path in place', async () => {
    const { dialog } = await open()
    fireEvent.click(within(dialog).getByRole('button', { name: 'Import…' }))
    const box = await within(dialog).findByRole('textbox', { name: 'Full path of the .ovsstyle file' })
    fireEvent.change(box, { target: { value: 'C:\\Users\\me\\내 스타일\\Noir.ovsstyle' } })
    fireEvent.click(within(dialog).getByRole('button', { name: 'Import' }))
    await waitFor(() => expect(posts('/api/styles/import')[0]?.body).toEqual({ path: 'C:\\Users\\me\\내 스타일\\Noir.ovsstyle', actor: HUMAN }))
  })

  it('the style this project uses says so on its status line and offers the newer version; Stop using is in ⋯', async () => {
    const { list } = await open()
    const plain = row(list, 'Plain explainer')
    expect(plain.querySelector('.style-status')!.textContent).toBe('Used by this project · version 1Update to version 2')
    expect(row(list, 'Noir').textContent).not.toContain('Used by this project')
    fireEvent.click(within(plain).getByRole('button', { name: 'Update to version 2' }))
    await waitFor(() => expect(posts('/api/styles/plain-explainer/use')[0]?.body).toEqual({ version: 2, actor: HUMAN }))
    // The status button does not open the card.
    expect(within(plain).getByRole('button', { name: 'Plain explainer' }).getAttribute('aria-expanded')).toBe('false')
    await waitFor(() => expect(gets('/api/styles').length).toBeGreaterThan(1))
    fireEvent.click(within(moreMenu(list, 'Plain explainer')).getByRole('menuitem', { name: 'Stop using' }))
    await waitFor(() => expect(posts('/api/styles/stop-using')[0]?.body).toEqual({ actor: HUMAN }))
  })

  it('the card header opens and closes the style; there is no Open button', async () => {
    const { list } = await open()
    const plain = row(list, 'Plain explainer')
    const head = within(plain).getByRole('button', { name: 'Plain explainer' })
    expect(head.getAttribute('aria-expanded')).toBe('false')
    expect(within(plain).queryByRole('button', { name: /^(Open|Close)/ })).toBeNull()
    // A click anywhere on the card's header (here its description) opens it; the chevron's button says so.
    fireEvent.click(within(plain).getByText('Cartoon explainers, one sentence one scene.'))
    expect(head.getAttribute('aria-expanded')).toBe('true')
    expect(await within(plain).findByRole('region', { name: 'The style Plain explainer' })).toBeTruthy()
    fireEvent.click(head)
    expect(head.getAttribute('aria-expanded')).toBe('false')
    // ⋯ does not open it.
    fireEvent.click(within(plain).getByRole('button', { name: 'More for Plain explainer' }))
    expect(head.getAttribute('aria-expanded')).toBe('false')
  })

  it('⋯ lists Rename, Export…, Stop using (on the style in use), then Delete… last after a line', async () => {
    const { list } = await open()
    const items = (menu: HTMLElement) => within(menu).getAllByRole('menuitem').map((i) => i.textContent)
    const plainMenu = moreMenu(list, 'Plain explainer')
    expect(items(plainMenu)).toEqual(['Rename', 'Export…', 'Stop using', 'Delete…'])
    expect(plainMenu.querySelector('[role=separator] + [role=menuitem]')!.textContent).toBe('Delete…')
    expect(within(plainMenu).getByRole('menuitem', { name: 'Delete…' }).className).toContain('danger')
    fireEvent.keyDown(plainMenu, { key: 'Escape' })
    await waitFor(() => expect(screen.queryByRole('menu', { name: 'More for Plain explainer' })).toBeNull())
    expect(items(moreMenu(list, 'Noir'))).toEqual(['Rename', 'Export…', 'Delete…'])
  })

  it('the status line: in use and current, a newer version, another style, no project', async () => {
    pin = { id: 'plain-explainer', name: 'Plain explainer', version: 2, updateAvailable: false, deleted: false }
    const { list } = await open()
    const status = (name: string) => row(list, name).querySelector('.style-status')!
    // In use and current: the brand dot, no button.
    expect(status('Plain explainer').textContent).toBe('Used by this project · version 2')
    expect(status('Plain explainer').querySelector('.style-status-line.newer')).toBeNull()
    expect(within(status('Plain explainer') as HTMLElement).queryByRole('button')).toBeNull()
    // Another style with a project open: its version and Use in this project.
    expect(status('Noir').textContent).toBe('Version 1Use in this project')
    fireEvent.click(within(status('Noir') as HTMLElement).getByRole('button', { name: 'Use in this project' }))
    await waitFor(() => expect(posts('/api/styles/noir/use')[0]?.body).toEqual({ actor: HUMAN }))
    expect(within(row(list, 'Noir')).getByRole('button', { name: 'Noir' }).getAttribute('aria-expanded')).toBe('false')
    cleanup()
    // A newer version: the amber dot (a signal) and Update to version 2.
    pin = { id: 'plain-explainer', name: 'Plain explainer', version: 1, updateAvailable: true, deleted: false }
    useStudio.setState({ styles: null })
    const again = await open()
    expect(again.list.querySelector('#style-plain-explainer .style-status-line.newer')).toBeTruthy()
    cleanup()
    // No project: the version only.
    pin = null
    useStudio.setState({ project: null, styles: null })
    const none = await open()
    expect(row(none.list, 'Noir').querySelector('.style-status')!.textContent).toBe('Version 1')
    expect(row(none.list, 'Plain explainer').querySelector('.style-status')!.textContent).toBe('Version 2')
  })

  it('opened, Update to version N is said once (on the card); the view offers Use this version only for an older one not in use', async () => {
    const { list } = await open()
    const view = await openStyle(list, 'Plain explainer')
    await waitFor(() => expect(within(view).getByRole('radiogroup', { name: 'Version' })).toBeTruthy())
    expect(screen.getAllByRole('button', { name: 'Update to version 2' })).toHaveLength(1)
    // Version 2 is the newest; version 1 is the one in use: neither offers it in the view.
    expect(within(view).queryByRole('button', { name: /^Use/ })).toBeNull()
    fireEvent.click(within(within(view).getByRole('radiogroup', { name: 'Version' })).getAllByRole('radio')[1]!)
    await waitFor(() => expect(gets('/api/styles/plain-explainer?version=1')).toHaveLength(1))
    expect(within(view).queryByRole('button', { name: /^Use/ })).toBeNull()
    // Export… is in ⋯ now.
    expect(within(view).queryByRole('button', { name: 'Export…' })).toBeNull()
  })

  it('an older version of a style not in use can be used from its view', async () => {
    pin = null
    useStudio.setState({ project: { ...useStudio.getState().project!, stylePin: undefined } as never })
    const { list } = await open()
    const view = await openStyle(list, 'Plain explainer')
    const versions = await within(view).findByRole('radiogroup', { name: 'Version' })
    expect(within(view).queryByRole('button', { name: 'Use this version' })).toBeNull()
    fireEvent.click(within(versions).getAllByRole('radio')[1]!)
    fireEvent.click(await within(view).findByRole('button', { name: 'Use this version' }))
    await waitFor(() => expect(posts('/api/styles/plain-explainer/use')[0]?.body).toEqual({ version: 1, actor: HUMAN }))
  })

  it('opens from File › Styles…, a place of its own apart from New project', async () => {
    mount()
    fireEvent.click(screen.getByRole('menuitem', { name: 'File' }))
    fireEvent.click(screen.getByRole('menuitem', { name: 'Styles…' }))
    const dialog = screen.getAllByRole('dialog')[0]!
    expect(within(dialog).getByRole('tab', { name: 'Styles' }).getAttribute('aria-selected')).toBe('true')
    expect(await within(dialog).findByRole('list', { name: 'Styles' })).toBeTruthy()
  })

  it('adds one from here: Save this project as a style… asks for a name (only with a project open)', async () => {
    const { dialog } = await open()
    fireEvent.click(within(dialog).getByRole('button', { name: 'Save this project as a style…' }))
    expect(useStudio.getState().saveStyle).toBe(true)
    cleanup()
    useStudio.setState({ project: null, dir: null, saveStyle: false })
    mount()
    act(() => openSettings('styles'))
    const d = screen.getAllByRole('dialog')[0]!
    expect((within(d).getByRole('button', { name: 'Save this project as a style…' }) as HTMLButtonElement).disabled).toBe(true)
  })

  it('says when there is none yet', async () => {
    styles = []
    pin = null
    mount()
    act(() => openSettings('styles'))
    expect(await screen.findByText('No styles yet. Ask the agent to save a project as a style.')).toBeTruthy()
  })
})

describe('an agent’s change', () => {
  /** The studio's first reads (a load, a re-sync): the styles are among them. */
  const load = async () => {
    await act(async () => {
      await useStudio.getState().refreshSide()
    })
    expect(useStudio.getState().styles?.styles.map((s) => s.id)).toEqual(styles.map((s) => (s as { id: string }).id))
  }
  type What = 'created' | 'edited' | 'copied' | 'renamed' | 'removed' | 'imported'
  const agentEvent = (style: string | undefined, what: What | undefined, name = 'Claude') =>
    act(() => useStudio.getState().handleEvent({ type: 'styles', actor: { kind: 'agent', name }, ...(style ? { style } : {}), ...(what ? { what } : {}) }))
  const toastOf = async (text: string, id: string | null) => {
    await waitFor(() => expect(useStudio.getState().toast).toBe(text))
    expect(useStudio.getState().toastAbout?.style).toEqual({ id })
  }

  it('the styles are read with the studio’s first reads and again on every event; the user’s own change brings no toast', async () => {
    mount()
    await load()
    const before = gets('/api/styles').length
    styles = [PLAIN]
    await act(async () => {
      useStudio.getState().handleEvent({ type: 'styles', actor: { kind: 'human', name: 'user' }, style: 'noir', what: 'removed' })
      await useStudio.getState().whenIdle()
    })
    expect(gets('/api/styles').length).toBe(before + 1)
    expect(useStudio.getState().styles?.styles.map((s) => s.id)).toEqual(['plain-explainer'])
    expect(useStudio.getState().toast).toBeNull()
  })

  it('an edit names the style the event names, with its version and change; Open shows it', async () => {
    mount()
    await load()
    styles = [PLAIN, { ...NOIR, version: 2, change: 'Harder light', at: '2026-12-11T12:00:00Z' }]
    agentEvent('noir', 'edited')
    await toastOf('Claude changed the style Noir (version 2): Harder light', 'noir')
    const toast = screen.getByTestId('toast')
    fireEvent.click(within(toast).getByRole('button', { name: 'Open' }))
    const dialog = await screen.findByRole('dialog', { name: 'Settings' })
    expect(within(dialog).getByRole('tab', { name: 'Styles' }).getAttribute('aria-selected')).toBe('true')
    const list = await within(dialog).findByRole('list', { name: 'Styles' })
    expect(await within(row(list, 'Noir')).findByRole('region', { name: 'The style Noir' })).toBeTruthy()
    expect(within(row(list, 'Plain explainer')).queryByRole('region')).toBeNull()
  })

  it('a rename, a new style, a copy, an import and a removal are each told as what they are', async () => {
    mount()
    // A rename keeps the version and `at`: the event's id says which.
    styles = [PLAIN, { ...NOIR, name: 'Night noir' }]
    agentEvent('noir', 'renamed', 'Codex')
    await toastOf('Codex renamed a style to Night noir.', 'noir')
    styles = [PLAIN, NOIR, { ...NOIR, id: 'chalk', name: 'Chalk', at: '2026-12-01T00:00:00Z' }]
    agentEvent('chalk', 'created', 'Codex')
    await toastOf('Codex made a new style: Chalk.', 'chalk')
    styles = [PLAIN, NOIR, { ...PLAIN, id: 'plain-explainer-2', name: 'Plain explainer 2', version: 1 }]
    agentEvent('plain-explainer-2', 'copied', 'Codex')
    await toastOf('Codex made a new style: Plain explainer 2.', 'plain-explainer-2')
    styles = [PLAIN, NOIR, { ...NOIR, id: 'noir-2', name: 'Noir (2)' }]
    agentEvent('noir-2', 'imported', 'Codex')
    await toastOf('Codex imported a style: Noir (2).', 'noir-2')
    styles = [PLAIN]
    agentEvent('noir', 'removed', 'Codex')
    await toastOf('Codex removed a style.', null)
  })

  it('the user’s import and an agent’s edit at once: the toast names the agent’s style', async () => {
    mount()
    await load()
    styles = [
      { ...PLAIN, version: 3, change: 'Shorter scenes', at: '2026-12-11T12:00:01Z' },
      NOIR,
      { ...NOIR, id: 'plain-received', name: 'Plain explainer received', at: '2026-12-11T12:00:02Z' },
    ]
    act(() => {
      useStudio.getState().handleEvent({ type: 'styles', actor: { kind: 'human', name: 'user' }, style: 'plain-received', what: 'imported' })
      useStudio.getState().handleEvent({ type: 'styles', actor: { kind: 'agent', name: 'Claude' }, style: 'plain-explainer', what: 'edited' })
    })
    await toastOf('Claude changed the style Plain explainer (version 3): Shorter scenes', 'plain-explainer')
  })

  it('no id (an older core) or a failed read gives the general line; Open shows the list', async () => {
    mount()
    await load()
    agentEvent(undefined, undefined)
    await toastOf('Claude changed your styles.', null)
    useStudio.setState({ toast: null, toastAbout: null })
    stylesFail = true
    agentEvent('noir', 'edited')
    await toastOf('Claude changed your styles.', null)
    // What was read before stays.
    expect(useStudio.getState().styles?.styles).toHaveLength(2)
    stylesFail = false
    fireEvent.click(within(screen.getByTestId('toast')).getByRole('button', { name: 'Open' }))
    const dialog = await screen.findByRole('dialog', { name: 'Settings' })
    const list = await within(dialog).findByRole('list', { name: 'Styles' })
    expect(within(list).queryByRole('region')).toBeNull()
  })

  it('in Korean, no particle follows a name', async () => {
    useStudio.setState({ lang: 'ko' })
    mount()
    styles = [{ ...PLAIN, name: 'Plain Explainer 시험', version: 3, change: 'Shorter scenes' }, NOIR]
    agentEvent('plain-explainer', 'edited')
    await toastOf('에이전트(Claude)가 스타일을 바꿨어요: Plain Explainer 시험 (버전 3) · Shorter scenes', 'plain-explainer')
    agentEvent('noir', 'renamed', 'agent')
    await toastOf('에이전트가 스타일 이름을 바꿨어요: Noir', 'noir')
    const particles = /\$\{[^}]+\}(이\(가\)|을\(를\)|은\(는\)|\(으\)로|\(이\)라는)/
    const source = (o: object): string[] => Object.values(o).flatMap((v) => (typeof v === 'function' ? [String(v)] : v && typeof v === 'object' ? source(v) : []))
    expect(source(ko.styles).filter((f) => particles.test(f))).toEqual([])
    // The check finds them where they are (another section still has them).
    expect(source(ko.techniques).some((f) => particles.test(f))).toBe(true)
  })
})

describe('words', () => {
  it('every new string is in Korean too', async () => {
    const keys = (o: object): string[] => Object.entries(o).flatMap(([k, v]) => (v && typeof v === 'object' ? keys(v).map((x) => `${k}.${x}`) : [k]))
    expect(keys(ko.styles).sort()).toEqual(keys(en.styles).sort())
    styles = []
    pin = null
    useStudio.setState({ lang: 'ko' })
    mount()
    act(() => openSettings('styles'))
    const dialog = screen.getAllByRole('dialog')[0]!
    expect(within(dialog).getByRole('tab', { name: '스타일' })).toBeTruthy()
    expect(await within(dialog).findByText(ko.styles.none)).toBeTruthy()
    expect(within(dialog).getByRole('button', { name: '가져오기…' })).toBeTruthy()
  })
})
