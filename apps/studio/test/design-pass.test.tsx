// The design pass (UI audit 2026-12-11, "Design mismatches"): each screen as DESIGN.md says it should be.
import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { Welcome } from '../src/panels/Welcome'
import { coverTile } from '../src/panels/MediaPanel'
import { describeEdit } from '../src/panels/HistoryPanel'
import { JobsPanel } from '../src/panels/JobsPanel'
import { en } from '../src/i18n/en'
import { ko } from '../src/i18n/ko'
import { askConfirm, ConfirmDialog } from '../src/ui/ConfirmDialog'
import { licenceName } from '../src/ui/LicenceBadge'
import { ProjectBar } from '../src/panels/Layout'
import { AddonStore } from '../src/panels/AddonStore'
import { ConversationList } from '../src/panels/ConversationList'
import { EditsPanel } from '../src/panels/EditsPanel'
import { useStudio } from '../src/store'

let dir = process.cwd()
while (!existsSync(join(dir, 'apps/studio/src/styles.css')) && dirname(dir) !== dir) dir = dirname(dir)
const css = readFileSync(join(dir, 'apps/studio/src/styles.css'), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '')
/** Every declaration block whose selector list includes `sel` exactly, joined. */
const rules = (sel: string) =>
  [...css.matchAll(/(^|\n|\})\s*([^{}@]+?)\s*\{([^{}]*)\}/g)]
    .filter((m) => m[2]!.split(',').map((s) => s.trim().replace(/\s+/g, ' ')).includes(sel))
    .map((m) => m[3])
    .join(';')

const reply = (body: unknown) => Promise.resolve(new Response(JSON.stringify(body), { status: 200, headers: { 'content-type': 'application/json' } }))

beforeEach(() => {
  localStorage.clear()
  useStudio.setState({ theme: 'system', language: 'system', lang: 'en', project: null })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

describe('welcome', () => {
  it('with no recent projects shows the shared empty state, as every empty place does', async () => {
    vi.stubGlobal('fetch', () => reply({ projects: [] }))
    render(<Welcome />)
    await act(async () => {})
    const recent = screen.getByRole('region', { name: 'Recent projects' })
    const empty = recent.querySelector('.empty-state')
    expect(empty).toBeTruthy()
    expect(within(empty as HTMLElement).getByText('Projects you open show up here.')).toBeTruthy()
  })

  it('centres the recent column’s first five on the start column (no empty band above it), and Show all grows it down instead of re-centring it', () => {
    expect(rules('.welcome')).toMatch(/grid-template-rows:\s*minmax\(0, 1fr\) auto minmax\(0, 1fr\)/)
    expect(rules('.welcome-start')).toMatch(/grid-row:\s*2/)
    // The whole height, measured (a size container), so its top can sit half the first five above the middle.
    expect(rules('.welcome-recent')).toMatch(/grid-row:\s*1 \/ 4/)
    expect(rules('.welcome-recent')).toMatch(/align-self:\s*stretch/)
    expect(rules('.welcome-recent')).toMatch(/container-type:\s*size/)
    expect(rules('.welcome-recent > h2')).toMatch(/margin-top:\s*max\(0px, calc\(50cqh - var\(--recent-half\)\)\)/)
  })

  it('dithers the drifting light with a faint grain so its gradients do not band', () => {
    expect(rules('.welcome-aurora::after')).toMatch(/background-image:\s*var\(--grain\)/)
  })
})

describe('scrollbar room', () => {
  it('takes the scrollbar’s kept room off the right padding, so a panel’s content sits as far from both sides', () => {
    expect(rules('::-webkit-scrollbar')).toMatch(/width:\s*var\(--scrollbar\)/)
    expect(rules('.tab-body')).toMatch(/padding-inline:\s*12px calc\(12px - var\(--scrollbar\)\)/)
    expect(rules('.settings-panel')).toMatch(/padding-inline:\s*18px calc\(18px - var\(--scrollbar\)\)/)
  })
})

describe('media list', () => {
  it('uses the full width: the top row and the rows’ thumbnails and buttons reach the panel’s edges, neither kept in', () => {
    expect(rules('.media-head')).not.toMatch(/padding/)
    // A row keeps 6 px for its hover fill, and the list reaches 6 px out for it, so the content sits at the edges.
    expect(rules('.media-item')).toMatch(/padding:\s*6px/)
    expect(rules('.media-list')).toMatch(/margin:\s*0 -6px/)
  })
})

describe('title bar', () => {
  it('puts what this PC is using midway between the project name and Render video (the room between them, shared)', () => {
    expect(rules('.project-bar .bar-start')).toMatch(/flex:\s*0 1 auto/)
    expect(rules('.project-bar .bar-start')).toMatch(/min-width:\s*0/)
    expect(rules('.project-bar .bar-end')).toMatch(/flex:\s*none/)
    expect(rules('.project-bar .usage-meters')).toMatch(/margin:\s*0 auto/)
    // With no meters (the welcome screen) the right side still sits at the right.
    expect(rules('.project-bar .bar-end')).toMatch(/margin-left:\s*auto/)
    expect(rules('.project-bar .usage-meters + .bar-end')).toMatch(/margin-left:\s*0/)
  })
})

describe('preview', () => {
  it('keeps no strip above the picture: the review tools sit in the playback bar, so the picture gets the room (DESIGN.md §1)', () => {
    expect(rules('.preview-area')).not.toMatch(/--tools-room|padding-top/)
  })

  it('shows the timecode in the neutral ink: emerald is the brand’s voice, not time (DESIGN.md §2)', () => {
    expect(rules('.transport .timecode')).not.toMatch(/var\(--brand\)/)
  })
})

describe('side panel', () => {
  it('puts an empty state in the middle of its tab, the same in every tab (DESIGN.md §8)', () => {
    expect(rules('.tab-body:has(.empty-state)')).toMatch(/display:\s*flex/)
    expect(rules('.tab-body .empty-state')).toMatch(/margin-block:\s*auto/)
    // Symmetric: no extra room above it.
    expect(rules('.empty-state')).toMatch(/padding:\s*var\(--sp-5\) var\(--sp-4\)/)
  })

  it('crops a video’s first frame to the Media row’s box, whatever its shape (DESIGN.md §5 Media rows)', () => {
    // A vertical video's tile (90 × 160) covers the 64 × 36 box, centred; the box keeps its height.
    const s = coverTile({ url: 'u', w: 90, h: 160, cols: 4 })
    expect(s.height).toBeUndefined()
    const scale = 64 / 90
    expect(s.backgroundSize).toBe(`${Math.round(4 * 90 * scale * 100) / 100}px auto`)
    expect(s.backgroundPosition).toBe(`0px ${-Math.round(((160 * scale - 36) / 2) * 100) / 100}px`)
    // A wide one (320 × 90) is scaled to the box's height and centred sideways.
    const w = coverTile({ url: 'u', w: 320, h: 90, cols: 2 })
    expect(w.backgroundPosition).toBe(`${-Math.round(((320 * (36 / 90) - 64) / 2) * 100) / 100}px 0px`)
  })

  it('names at most two files of an import, then how many more', () => {
    expect(describeEdit('Import a.mp4, b.mp4, c.png, d.png, e.wav, f.mp4', en)).toBe('Import media: a.mp4, b.mp4 and 4 more')
    expect(describeEdit('Import a.mp4, b.mp4, c.png', ko)).toBe('미디어 가져오기: a.mp4, b.mp4 외 1개')
    expect(describeEdit('Import a.mp4, b.mp4', en)).toBe('Import media: a.mp4, b.mp4')
    // The core's list of files wins over the words: a name with ", " in it is one file.
    expect(describeEdit('Import a, b.png, c.mp4, d.mp4', en, ['a, b.png', 'c.mp4', 'd.mp4'])).toBe('Import media: a, b.png, c.mp4 and 1 more')
    expect(describeEdit('Undo: Import a, b.png', ko, ['a, b.png'])).toBe('미디어 가져오기: a, b.png 실행 취소')
    expect(rules('.history-panel .row-text')).toMatch(/-webkit-line-clamp:\s*2/)
  })

  it('says a finished job is done in green, and folds finished playback preparation into one row', () => {
    const job = (id: string, kind: string, subject: string, state: string) => ({ id, kind, label: `${kind} ${subject}`, subject, state, progress: state === 'done' ? 1 : 0.5, etaSec: null, error: null, result: null, log: [] })
    useStudio.setState({
      jobs: [
        job('1', 'proxy', 'a.mp4', 'done'),
        job('2', 'thumbs', 'a.mp4', 'done'),
        job('3', 'waveform', 'b.wav', 'done'),
        job('4', 'proxy', 'c.mp4', 'running'),
        job('5', 'render', 'Main', 'done'),
      ] as never,
    })
    render(<JobsPanel />)
    const rows = screen.getAllByTestId('job-row')
    const names = rows.map((r) => r.querySelector('.job-name')!.textContent)
    expect(names).toEqual(['Render Main', 'Preparing c.mp4 for playback', 'Prepared 2 files for playback'])
    const done = rows[0]!.querySelector('.job-state')!
    expect(done.className).toContain('state-done')
    expect(rules('.job-state.state-done')).toMatch(/color:\s*var\(--ok\)/)
    // The folded row says it is done in its own words, not twice ("Prepared … done").
    expect(rows[2]!.querySelector('.job-state')).toBeNull()
    // The state word keeps the second-line size it had as .muted.
    expect(rules('.job-state')).toMatch(/font-size:\s*var\(--fs-small\)/)
  })

  it('clips a long name on glass to three lines instead of mid-line', () => {
    expect(rules('.thumb-name')).toMatch(/-webkit-line-clamp:\s*3/)
  })

  it('draws both two-way view switches the same way, the chosen one amber (DESIGN.md §2, §5)', () => {
    const chosen = ".dialog .store-switch[role='tablist'] [role='tab'][aria-selected='true']"
    expect(rules(chosen)).toMatch(/background:\s*var\(--tally-wash\)/)
    // One rule draws both.
    expect(rules('.gen-pill.on')).toBe(rules(chosen))
  })
})

describe('dialogs', () => {
  it('are centred in the window (DESIGN.md §5), never pinned at a share of its height', () => {
    expect(rules('.dialog')).toMatch(/inset:\s*0/)
    expect(rules('.dialog')).toMatch(/margin:\s*auto/)
    expect(rules('.dialog')).toMatch(/height:\s*fit-content/)
    const pinned = [...css.matchAll(/(^|\n|\})\s*([^{}@]+?)\s*\{([^{}]*)\}/g)].filter((m) => /\.dialog\b/.test(m[2]!) && !/::|backdrop/.test(m[2]!) && /(^|[;\s])(top|transform):/.test(m[3]!))
    expect(pinned.map((m) => m[2]!.trim())).toEqual([])
    // Settings keeps one height for every section, so the centred dialog never jumps between them.
    expect(rules('.dialog.settings')).toMatch(/(^|[;\s])height:\s*min\(/)
  })

  it('a destructive answer is not the brand’s primary: a plain button with red words', async () => {
    render(<ConfirmDialog />)
    act(() => void askConfirm('Delete the look?', 'Delete', undefined, true))
    const d = screen.getByRole('dialog', { name: 'Delete the look?' })
    const del = within(d).getByRole('button', { name: 'Delete' })
    expect(del.classList.contains('primary')).toBe(false)
    expect(del.classList.contains('danger')).toBe(true)
    expect(rules('button.danger')).toMatch(/color:\s*var\(--cue-ink\)/)
    // Focus still starts on Cancel.
    expect(document.activeElement).toBe(within(d).getByRole('button', { name: 'Cancel' }))
  })

  it('names licences instead of showing the core’s ids', () => {
    expect(licenceName('cc-by-nc-4.0', en)).toBe('CC BY-NC 4.0')
    expect(licenceName('apache-2.0', en)).toBe('Apache 2.0')
    expect(licenceName('flux-1-dev-non-commercial-license', en)).toBe('FLUX.1 [dev] Non-Commercial License')
    expect(licenceName('unknown', en)).toBe('Licence not stated')
    expect(licenceName('unknown', ko)).toBe('라이선스 정보 없음')
    expect(licenceName('', ko)).toBe('라이선스 정보 없음')
    expect(licenceName('My own terms', en)).toBe('My own terms')
  })

  it('the typed-path prompt for a render replaces the bar’s Render video, so there is one', () => {
    useStudio.setState({ project: { name: 'P' } as never, pathPrompt: 'render' })
    render(<ProjectBar />)
    expect(screen.getAllByRole('button', { name: 'Render video' })).toHaveLength(1)
    expect(screen.queryByTestId('btn-render')).toBeNull()
    useStudio.setState({ project: null, pathPrompt: null })
  })
})

describe('settings', () => {
  const openSettings = (tab: string) => {
    vi.stubGlobal('fetch', () => new Promise<Response>(() => undefined))
    render(<ProjectBar />)
    fireEvent.click(screen.getByRole('menuitem', { name: 'File' }))
    fireEvent.click(screen.getByRole('menuitem', { name: /Settings/ }))
    const dialog = screen.getByRole('dialog', { name: 'Settings' })
    fireEvent.click(within(dialog).getByRole('tab', { name: tab }))
    return dialog
  }

  it('every section opens with its title, and no group under it says the title again', () => {
    for (const tab of ['General', 'Appearance', 'Models', 'Accounts', 'Updates', 'Developer']) {
      const dialog = openSettings(tab)
      const panel = within(dialog).getByRole('tabpanel')
      expect(within(panel).getByRole('heading', { level: 3 }).textContent, tab).toBe(tab)
      const legends = [...panel.querySelectorAll('legend')].map((l) => l.textContent)
      expect(legends, tab).not.toContain(tab)
      cleanup()
    }
  })

  it('a group without a legend of its own is named by its section’s title', () => {
    const dialog = openSettings('Developer')
    expect(within(dialog).getByRole('group', { name: 'Developer' })).toBeTruthy()
  })

  it('says outside the installed app which version runs, in one sentence pair from the dictionary', () => {
    expect(en.updates.devOnlyWith('0.1.0')).toBe('Updates work in the installed app. This is version 0.1.0.')
    expect(ko.updates.devOnlyWith('0.1.0')).toBe('업데이트는 설치된 앱에서 동작해요. 지금 버전: 0.1.0')
  })

  it('keeps the space of a section between groups, so a legend never touches the group above', () => {
    expect(rules('.settings-field + .settings-field')).toMatch(/margin-top:\s*var\(--sp-5\)/)
  })

  it('names the adult add-ons group apart from its checkbox', () => {
    const dialog = openSettings('Models')
    expect(within(dialog).getByText('Adult add-ons', { selector: 'legend' })).toBeTruthy()
    expect(within(dialog).getByRole('checkbox', { name: 'Show adult add-ons' })).toBeTruthy()
  })

  it('Updates outside the installed app: one card that says so, with the version when it is known', () => {
    const dialog = openSettings('Updates')
    const panel = within(dialog).getByRole('tabpanel')
    const card = panel.querySelector('.empty-state')
    expect(card?.textContent).toContain('Updates work in the installed app.')
  })

  it('a technique’s code opens inside its row’s card', () => {
    expect(rules('.tech-row')).toMatch(/background:\s*var\(--lg-fill\)/)
    expect(rules('.tech-row > .look-row')).toMatch(/background:\s*none/)
  })
})

describe('settings › styles', () => {
  it('leaves room between Save this project as a style… / Import… and the list under them', () => {
    expect(rules('.styles-top')).toMatch(/margin-bottom:\s*var\(--sp-3\)/)
  })
})

describe('model library', () => {
  it('puts the Models / Add-ons switch in the header row beside the title, not flush under its line', () => {
    expect(rules('.store-head')).toMatch(/display:\s*flex/)
    expect(rules('.store-head')).toMatch(/align-items:\s*center/)
    expect(rules('.store-head')).toMatch(/border-bottom/)
    expect(rules('.store-switch')).toMatch(/margin:\s*0;/)
  })

  it('lights the switch’s other pill on hover, as a button does', () => {
    expect(rules(".dialog .store-switch[role='tablist'] [role='tab']:hover:not([aria-selected='true'])")).toMatch(/background:\s*var\(--btn-bg-hi\)/)
  })

  it('keeps amber for the agent and green for done: Commercial OK, Installable, slow and code are neutral', () => {
    expect(rules('.licence-badge.use-commercial')).not.toMatch(/--tally|--ok/)
    for (const s of ['.store-status.is-installable', '.store-version-status.is-installable', '.store-code', '.store-status.is-slow', '.store-version-status.is-slow']) {
      expect(rules(s), s).not.toMatch(/--tally|--ok\b/)
    }
    // Installed (ready) is done: green stays.
    expect(rules('.store-status.is-ready')).toMatch(/var\(--ok\)/)
  })

  it('an add-on family missing is the shared empty state, with Open Models', async () => {
    vi.stubGlobal('fetch', (url: string) => reply(String(url).includes('families') ? { families: [] } : { addons: [], cards: [] }))
    render(<AddonStore onModels={() => {}} />)
    const empty = await waitFor(() => {
      const e = document.querySelector('.addon-store .empty-state')
      if (!e) throw new Error('no empty state yet')
      return e as HTMLElement
    })
    expect(within(empty).getByRole('button', { name: 'Open Models' })).toBeTruthy()
  })
})

describe('agent window', () => {
  it('no conversations: the shared empty state', () => {
    useStudio.setState({ conversations: { current: null, conversations: [] } as never })
    render(<ConversationList onDone={() => {}} />)
    const empty = document.querySelector('.conversation-list .empty-state')
    expect(empty?.textContent).toContain('No conversations yet.')
  })
})

describe('words', () => {
  const strings = (o: unknown, path = ''): [string, string][] =>
    typeof o === 'string' ? [[path, o]] : o && typeof o === 'object' ? Object.entries(o).flatMap(([k, v]) => strings(v, `${path}.${k}`)) : []

  it('a command that asks for more ends in “…” on the welcome screen too (DESIGN.md §6)', () => {
    expect(en.welcome.openProject).toBe('Open project…')
    expect(ko.welcome.openProject).toBe('프로젝트 열기…')
    expect(en.welcome.newProject).toBe('New project…')
    expect(ko.welcome.newProject).toBe('새 프로젝트…')
  })

  it('no line ends with an ellipsis and then a full stop', () => {
    for (const [lang, m] of [['en', en], ['ko', ko]] as const) {
      const bad = strings(m).filter(([, s]) => /…\./.test(s))
      expect(bad, lang).toEqual([])
    }
  })

  it('a comment’s time reads as the transport’s timecode, through the dictionary', () => {
    expect(en.preview.timecode(20, 30)).toBe('00:00.67 (f20)')
    expect(ko.preview.timecode(3725, 25)).toBe('02:29.00 (f3725)')
    const seq = 's1'
    useStudio.setState({ project: { fps: 30 } as never, currentSequence: seq, comments: [{ id: 'c', sequence: seq, at: 20, status: 'pending', text: 'x', region: null, author: { kind: 'human', name: 'user' }, createdAt: '' }] as never })
    render(<EditsPanel />)
    expect(screen.getByText('00:00.67 (f20)')).toBeTruthy()
    useStudio.setState({ project: null, comments: [] })
  })

  it('Korean tabs give Latin names (VFX) the weight of the Hangul beside them', () => {
    expect(rules(':lang(ko) .tabs button')).toMatch(/font-weight:\s*400/)
  })
})
