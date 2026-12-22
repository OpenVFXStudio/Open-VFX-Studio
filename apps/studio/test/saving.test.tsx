// Whether the project is saved (the title bar, the strip under it): "Saved" only while every edit is in the folder, and a save
// that fails is told until one works.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, render, screen } from '@testing-library/react'
import { applyOps, createProject, type Op } from '@ovs/project'
import { ApiError, type Api } from '../src/api'
import { savingEn, savingKo } from '../src/i18n/saving'
import { ProjectBar } from '../src/panels/Layout'
import { SaveStrip } from '../src/panels/SaveStrip'
import { createStudioStore, useStudio, type SaveProblem } from '../src/store'

const FULL: SaveProblem = { code: 'diskFull', message: 'project.json: There is not enough space on the disk. (os error 112)' }
const human = { kind: 'human', name: 'user' } as const

/** A core with one project: an edit is accepted, its event and its save come when the test says so. */
function core(first: { savedRev?: number; saveProblem?: SaveProblem } = {}) {
  const p = createProject('T')
  let state = { project: p.project, sequences: new Map([[p.sequence.id, p.sequence]]) }
  let rev = 5
  let gate: Promise<void> | null = null
  const events: (() => void)[] = []
  const store = createStudioStore({
    get: async (path: string) => {
      if (path === '/api/project') {
        const now = { dir: '/p', project: state.project, rev, savedRev: rev, ...first }
        await gate
        return now
      }
      if (path.startsWith('/api/sequence/')) return { ...p.sequence, ...state.sequences.get(p.sequence.id), rev }
      throw new ApiError(400, { code: 'NotFound', message: 'not here' })
    },
    post: async (_: string, body: unknown) => {
      const b = body as { clientBatchId: string; ops: Op[] }
      const r = applyOps(state, b.ops, human, new Map())
      if (!r.ok) throw new Error(r.error.message)
      state = r.state
      const at = ++rev
      events.push(() => store.getState().handleEvent({ type: 'ops', actor: human, ops: b.ops, touched: r.touched, rev: at, clientBatchId: b.clientBatchId }))
      return { rev: at }
    },
  } as unknown as Api)
  const save = (at: number, problem: SaveProblem | null = null) => store.getState().handleEvent({ type: 'save', rev: at, problem })
  const mark = (id: string) => store.getState().applyLocal([{ op: 'addMarker', sequence: p.sequence.id, marker: { id, at: 1, label: 'm', kind: 'marker' } } as Op])
  return { store, save, mark, echo: () => events.splice(0).forEach((f) => f()), hold: (g: Promise<void> | null) => (gate = g) }
}

describe('what the store knows of saving', () => {
  it('an edit is unsaved until its save ends, not only until the core took it', async () => {
    const { store, save, mark, echo } = core()
    await store.getState().load()
    expect(store.getState().unsaved).toBe(false)
    await mark('m1')
    // Taken, its event still to come.
    expect(store.getState()).toMatchObject({ saving: false, unsaved: true })
    echo()
    expect(store.getState().unsaved).toBe(true)
    save(6)
    expect(store.getState().unsaved).toBe(false)
    // Two edits, the save of the first.
    await mark('m2')
    await mark('m3')
    echo()
    save(7)
    expect(store.getState().unsaved).toBe(true)
    save(8)
    expect(store.getState().unsaved).toBe(false)
  })

  it('a save that fails is kept until one works, which is said', async () => {
    const { store, save, mark, echo } = core()
    await store.getState().load()
    await mark('m1')
    echo()
    save(5, FULL)
    expect(store.getState()).toMatchObject({ saveProblem: FULL, unsaved: true, toast: null })
    await mark('m2')
    echo()
    save(7)
    expect(store.getState()).toMatchObject({ saveProblem: null, unsaved: false, toast: savingEn.saves.again })
    // A save like any other says nothing.
    store.getState().dismissToast()
    save(7)
    expect(store.getState().toast).toBeNull()
  })

  it('a window opened meanwhile hears of it, and a save that ends while it reads counts', async () => {
    const failing = core({ savedRev: 3, saveProblem: FULL })
    await failing.store.getState().load()
    expect(failing.store.getState()).toMatchObject({ saveProblem: FULL, unsaved: true })
    const { store, save, hold } = core({ savedRev: 3, saveProblem: FULL })
    let go = () => {}
    hold(new Promise<void>((r) => (go = r)))
    const loading = store.getState().load()
    save(5)
    go()
    await loading
    expect(store.getState()).toMatchObject({ saveProblem: null, unsaved: false })
  })
})

describe('what the person sees', () => {
  beforeEach(() => {
    vi.stubGlobal('fetch', async () => new Response('{}', { status: 200 }))
    const p = createProject('T')
    useStudio.setState({ lang: 'en', project: p.project, dir: '/p', saving: false, unsaved: false, saveProblem: null, toast: null })
  })
  afterEach(() => {
    cleanup()
    vi.unstubAllGlobals()
    useStudio.setState({ project: null, dir: null, unsaved: false, saveProblem: null, lang: 'en' })
  })

  it('Saved only when it is', () => {
    render(<ProjectBar />)
    expect(screen.getByText('Saved')).toBeTruthy()
    act(() => useStudio.setState({ unsaved: true }))
    expect(screen.queryByText('Saved')).toBeNull()
    expect(screen.getByText('Saving…')).toBeTruthy()
    act(() => useStudio.setState({ saveProblem: FULL }))
    expect(screen.queryByText('Saving…')).toBeNull()
    expect(screen.getByText('Not saved')).toBeTruthy()
  })

  it('a line says why and that OVS tries again, in both languages', () => {
    render(<SaveStrip />)
    expect(screen.queryByRole('alert')).toBeNull()
    act(() => useStudio.setState({ saveProblem: FULL }))
    expect(screen.getByRole('alert').textContent).toBe(`${savingEn.saves.why.diskFull} ${savingEn.saves.keepOpen}`)
    act(() => useStudio.setState({ lang: 'ko' }))
    expect(screen.getByRole('alert').textContent).toBe(`${savingKo.saves.why.diskFull} ${savingKo.saves.keepOpen}`)
    // A reason this version has no words for.
    act(() => useStudio.setState({ lang: 'en', saveProblem: { code: 'moon' as never, message: 'x' } }))
    expect(screen.getByRole('alert').textContent).toContain(savingEn.saves.why.other)
  })
})
