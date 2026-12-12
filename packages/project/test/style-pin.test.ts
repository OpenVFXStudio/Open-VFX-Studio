// The project's style pin (`stylePin`): one optional { id, version }, set and removed by two undoable ops.
// Mirrors crates/ovs-project/tests/style_pin.rs.
import { readFileSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'
import { applyOps, createProject, History, ProjectSchema, type Actor, type Locks, type Op, type OpState } from '../src/index.js'

const human: Actor = { kind: 'human', name: 'josh' }
const agent: Actor = { kind: 'agent', name: 'claude' }
const noLocks: Locks = new Map()

function setup(): OpState {
  const { project, sequence } = createProject('Demo')
  return { project, sequences: new Map([[sequence.id, sequence]]) }
}

const okR = (r: ReturnType<typeof applyOps>) => {
  if (!r.ok) throw new Error(`${r.error.code}: ${r.error.message}`)
  return r
}
const run = (state: OpState, ops: Op[]) => okR(applyOps(state, ops, human, noLocks))

describe('style pin', () => {
  it('sets, moves and removes the style pin, and undo puts back the old one', () => {
    const s0 = setup()
    const s1 = run(s0, [{ op: 'setStylePin', style: 'neon', version: 1 }])
    expect(s1.state.project.stylePin).toEqual({ id: 'neon', version: 1 })
    expect(s1.inverse).toEqual([{ op: 'removeStylePin' }])
    expect(s0.project.stylePin).toBeUndefined()

    const s2 = run(s1.state, [{ op: 'setStylePin', style: 'neon', version: 3 }])
    expect(s2.state.project.stylePin).toEqual({ id: 'neon', version: 3 })
    expect(s2.inverse).toEqual([{ op: 'setStylePin', style: 'neon', version: 1 }])

    const back = run(s2.state, s2.inverse)
    expect(back.state.project.stylePin).toEqual({ id: 'neon', version: 1 })

    const s3 = run(back.state, [{ op: 'removeStylePin' }])
    expect('stylePin' in s3.state.project).toBe(false)
    expect(s3.inverse).toEqual([{ op: 'setStylePin', style: 'neon', version: 1 }])

    const again = run(s3.state, s3.inverse)
    expect(again.state.project.stylePin).toEqual({ id: 'neon', version: 1 })
  })

  it('removing a pin that is not there is a no-op with no inverse', () => {
    const s0 = setup()
    const r = run(s0, [{ op: 'removeStylePin' }])
    expect(r.inverse).toEqual([])
    expect(r.state.project).toStrictEqual(s0.project)
  })

  it('rejects a malformed pin with Invalid and leaves the state alone', () => {
    const s0 = setup()
    const bad = [
      { op: 'setStylePin', style: '', version: 1 },
      { op: 'setStylePin', style: 'neon' },
      { op: 'setStylePin', style: 'neon', version: 0 },
      { op: 'setStylePin', style: 'neon', version: 1.5 },
      { op: 'setStylePin', version: 1 },
    ] as unknown as Op[]
    for (const op of bad) {
      const r = applyOps(s0, [op], human, noLocks)
      expect(r.ok).toBe(false)
      if (!r.ok) expect(r.error.code).toBe('Invalid')
    }
    expect(s0.project.stylePin).toBeUndefined()
  })

  it('a project without a pin writes no stylePin key', () => {
    const s = setup()
    expect('stylePin' in s.project).toBe(false)
    expect('stylePin' in ProjectSchema.parse(JSON.parse(JSON.stringify(s.project)))).toBe(false)
  })

  it('an old project file without stylePin loads', () => {
    const file = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../crates/ovs-project/tests/fixtures/ts-made-project/project.json')
    const project = ProjectSchema.parse(JSON.parse(readFileSync(file, 'utf8')))
    expect(project.stylePin).toBeUndefined()
  })

  it('the pin conflict label is style:<id>', () => {
    // A run set the pin, then its recorded inverse can no longer be applied: the plan names the pin.
    const s = run(setup(), [{ op: 'setStylePin', style: 'neon', version: 1 }])
    const history = new History()
    const r = history.beginRun(agent, 'pick a style')
    history.record({
      actor: agent,
      runId: r.id,
      description: 'pin neon',
      ops: [{ op: 'setStylePin', style: 'neon', version: 1 }],
      inverse: [{ op: 'setStylePin', style: 'neon', version: 0 }],
      touched: {},
    })
    const plan = history.undoPlan({ runId: r.id }, () => undefined, s.state)
    expect(plan.conflicts).toEqual(['style:neon'])
  })
})
