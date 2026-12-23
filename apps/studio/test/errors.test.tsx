// @vitest-environment jsdom
// What the core refuses reaches the person in plain words, never as "400 Invalid: op 0 …" (DESIGN.md §0).
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { ApiError } from '../src/api'
import { plainError, plainRefusal, technicalOf } from '../src/errors'
import { en } from '../src/i18n/en'
import { ko } from '../src/i18n/ko'
import { Toast } from '../src/panels/Layout'
import { useStudio } from '../src/store'

const SRC = join(__dirname, '../src')
const CRATES = join(__dirname, '../../../crates')
const refused = (code: string, message: string, status = 409) => new ApiError(status, { code, message })

let log: ReturnType<typeof vi.spyOn>
beforeEach(() => {
  log = vi.spyOn(console, 'error').mockImplementation(() => undefined)
})
afterEach(() => {
  cleanup()
  log.mockRestore()
  useStudio.setState({ toast: null, toastAbout: null, lang: 'en' })
})

// Each as the core sends it.
const CASES: [name: string, e: unknown, en: string, ko: string][] = [
  ['a locked track', refused('Locked', 'op 0 (moveItem): track 배경 (BGM) (tr_9x) is locked: unlock it with setTrack {locked: false} first'), en.timeline.trackLocked('배경 (BGM)'), ko.timeline.trackLocked('배경 (BGM)')],
  ['an agent holds the item', refused('Locked', 'item it_1 is locked by agent claude'), en.errors.agentHolds, ko.errors.agentHolds],
  ['another window holds the item', refused('Locked', 'item it_1 is locked by human user'), en.errors.heldElsewhere, ko.errors.heldElsewhere],
  ['changed meanwhile', refused('StaleVersion', 'item it_1 is at version 4, expected 3'), en.errors.code.StaleVersion, ko.errors.code.StaleVersion],
  ['gone meanwhile', refused('NotFound', 'op 0 (setItem): item it_1 not found'), en.errors.gone, ko.errors.gone],
  ['something is there already', refused('Overlap', 'op 0 (addItem): it_1 overlaps it_2 on track tr_1'), en.errors.code.Overlap, ko.errors.code.Overlap],
  ['a file that is gone', refused('Invalid', 'no such file: C:\\내 영상\\take 1.mp4', 400), en.errors.fileGone('take 1.mp4'), ko.errors.fileGone('take 1.mp4')],
  ['a file it cannot read', refused('Invalid', 'cannot read media C:\\a\\b.txt: Invalid data found', 400), en.errors.fileUnreadable('b.txt'), ko.errors.fileUnreadable('b.txt')],
  ['a folder without a project', refused('NotFound', 'no project at C:\\work\\Intro', 404), en.errors.noProjectThere('Intro'), ko.errors.noProjectThere('Intro')],
  ['a project of a newer OVS', refused('ProjectNewer', 'C:\\work\\Intro\\project.json was made with a newer Open VFX Studio (project schema 4)'), en.errors.code.ProjectNewer, ko.errors.code.ProjectNewer],
  ['a full disk', refused('Internal', 'write project.json: There is not enough space on the disk. (os error 112)', 500), en.errors.diskFull, ko.errors.diskFull],
  ['a file in use', refused('Internal', 'The process cannot access the file (os error 32)', 500), en.errors.noAccess, ko.errors.noAccess],
  ['a folder that cannot be made', refused('NotFound', 'the folder Q:\\내 영상 cannot be made: 지정된 경로를 찾을 수 없습니다. (os error 3)', 404), en.errors.noFolder('Q:\\내 영상'), ko.errors.noFolder('Q:\\내 영상')],
  ['a folder on a drive that is gone', refused('Internal', '지정된 경로를 찾을 수 없습니다. (os error 3)', 500), en.errors.gone, ko.errors.gone],
  ['a model to install', new ApiError(409, { code: 'NeedsModel', message: 'This needs SAM 2.1 (download: 3.7 GB), which is not installed yet. Install it first (install_model sam2).', modelName: 'SAM 2.1', download: { gb: 3.68, packagesGb: 2.8 } }), en.errors.needsModel('SAM 2.1', '3.7\u00a0GB'), ko.errors.needsModel('SAM 2.1', '3.7\u00a0GB')],
  ['code that needs a package that is not here', new ApiError(400, { code: 'PipelineImports', message: "pipeline.py line 1: soundfile is not in the engine's Python.", missing: ['soundfile', 'cv2'] }), en.errors.noPackage('soundfile, cv2'), ko.errors.noPackage('soundfile, cv2')],
  ['the core does not answer', new TypeError('Failed to fetch'), en.errors.unreachable, ko.errors.unreachable],
  ['a value out of range', refused('Invalid', 'op 0 (setItem): speed must be at most 100', 400), en.errors.invalid, ko.errors.invalid],
  ['anything else', refused('Internal', 'thread panicked', 500), en.errors.general, ko.errors.general],
  ['an answer that is not the core’s', refused('Http', '<html>Bad gateway</html>', 502), en.errors.general, ko.errors.general],
]

describe('failures in plain words', () => {
  it.each(CASES)('%s', (_name, e, english, korean) => {
    expect(plainError(e, en)).toBe(english)
    expect(plainError(e, ko)).toBe(korean)
    // Nothing of the core's own way of speaking: codes, op numbers, tool names.
    for (const s of [english, korean]) expect(s).not.toMatch(/\bop \d|\b[45]\d\d\b|setTrack|install_model|Invalid|it_1|os error/)
    // The technical text is in the log.
    expect(log).toHaveBeenCalledWith(expect.any(String), expect.stringContaining((e as ApiError).error?.message ?? 'Failed to fetch'))
  })

  it('the technical text is kept only behind a sentence that does not say what happened', () => {
    const said = plainError(refused('Internal', 'thread panicked', 500), en)
    expect(technicalOf(en.store.editFailed(said))).toBe('Internal: thread panicked')
    expect(technicalOf(plainRefusal({ code: 'Overlap', message: 'x overlaps y' }, en))).toBeNull()
  })

  it('the core still words them the way they are read here', () => {
    const rs = (f: string) => readFileSync(join(CRATES, f), 'utf8')
    expect(rs('ovs-core/src/import.rs')).toContain('"no such file: {}"')
    expect(rs('ovs-core/src/import.rs')).toContain('"cannot read media {}: {first}"')
    expect(rs('ovs-core/src/service.rs')).toContain('"no project at {}"')
    expect(rs('ovs-core/src/service.rs')).toContain('"the folder {name} cannot be made: {e}"')
    expect(rs('ovs-core/src/service.rs')).toContain('"item {item} is locked by {} {}"')
    expect(rs('ovs-project/src/ops/engine.rs')).toContain('"track {} ({}) is locked: ')
    expect(rs('ovs-core/src/vfx/mod.rs')).toContain('json!({"modelName": r.name, "download": download::now(m, r)})')
  })

  it('a LUT that cannot be used says which file and why', () => {
    const said = (message: string) => plainRefusal({ code: 'Invalid', message }, en)
    expect(said('the LUT luts/film.cube: this is a 1D LUT (it changes each channel on its own): use a 3D LUT, or the curves')).toBe(en.errors.lut1d('film.cube'))
    expect(said('film look.cube: a LUT is 2 to 65 points a side, this one is 1')).toBe(en.errors.lutBroken('film look.cube'))
    expect(said('the LUT luts/film.cube cannot be read: The system cannot find the file')).toBe(en.errors.fileGone('film.cube'))
  })

  it('no other file shows an error’s own message', () => {
    // Not said to the person: the recorder's messages between windows, an effect badge's tooltip, texts passed on to
    // a card that has words for the code, and a schema's refusal handed to errors.ts.
    const allowed: Record<string, RegExp> = {
      'recorder/bridge.ts': /./,
      'recorder/client.ts': /./,
      'preview/EffectFrame.tsx': /title: error\.message/,
      'effectCatalog.ts': /entry\.error = /,
      'panels/ModelStore.tsx': /code: e\.error\.code|why: e\.error\.message/,
      'panels/SpeedSection.tsx': /plainRefusal\(/,
      'graph/state.ts': /plainRefusal\(/,
      'recording.ts': /throw refusal\(/,
      'errors.ts': /./,
      'api.ts': /./,
    }
    const found: string[] = []
    for (const f of readdirSync(SRC, { recursive: true, encoding: 'utf8' })) {
      if (!/\.tsx?$/.test(f)) continue
      const file = f.replaceAll('\\', '/')
      readFileSync(join(SRC, f), 'utf8')
        .split(/\r?\n/)
        .forEach((line, i) => {
          if (/\b(e|err|error|again|e2)\.(error\.)?message\b|String\((e|err|error|again|e2)\)/.test(line) && !allowed[file]?.test(line)) found.push(`${file}:${i + 1} ${line.trim()}`)
        })
    }
    expect(found).toEqual([])
  })
})

describe('the toast', () => {
  it('shows the technical text behind Details, and stays while it is read', () => {
    useStudio.getState().showToast(en.store.editFailed(plainError(refused('Invalid', 'op 0 (setItem): speed must be at most 100', 400), en)))
    render(<Toast />)
    expect(screen.getByTestId('toast').textContent).not.toContain('op 0')
    fireEvent.click(screen.getByRole('button', { name: 'Details' }))
    const text = screen.getByText('Invalid: op 0 (setItem): speed must be at most 100')
    expect(screen.queryByRole('button', { name: 'Details' })).toBeNull()
    fireEvent.click(text)
    expect(useStudio.getState().toast).not.toBeNull()
    fireEvent.click(screen.getByTestId('toast'))
    expect(useStudio.getState().toast).toBeNull()
  })

  it('has no Details when the sentence says it all', () => {
    useStudio.getState().showToast(plainError(refused('Overlap', 'it_1 overlaps it_2'), en))
    render(<Toast />)
    expect(screen.queryByRole('button', { name: 'Details' })).toBeNull()
  })
})
