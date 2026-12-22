// History rows read as words, not op names: the core records `splitItem`, `addItem ×2, moveItem`, `Undo: …` (agents
// read those), and the studio shows them in the user's language.
import { describe, expect, it } from 'vitest'
import { en } from '../src/i18n/en'
import { ko } from '../src/i18n/ko'
import { describeEdit, actorName, filesOf } from '../src/panels/HistoryPanel'
import { EDIT_NAMES } from '../src/timeline/editNames'

describe('history labels', () => {
  it('an Undo or Redo of an import has the files of the import, as the core listed them', () => {
    const who = { kind: 'human', name: 'you' } as const
    const e = (id: string, extra: object) => ({ id, actor: who, runId: null, description: '', at: '', undone: false, ...extra })
    const imp = e('e1', { description: 'Import a, b.png', files: ['a, b.png'] })
    const undo = e('e2', { description: 'Undo: Import a, b.png', undoOf: { entryId: 'e1' } })
    const redo = e('e3', { description: 'Undo: Undo: Import a, b.png', undoOf: { entryId: 'e2' } })
    const all = [imp, undo, redo]
    expect(filesOf(redo, all)).toEqual(['a, b.png'])
    expect(describeEdit(redo.description, en, filesOf(redo, all))).toBe('Redo Import media: a, b.png')
    expect(filesOf(e('e4', { description: 'splitItem' }), all)).toBeUndefined()
  })

  it('names hand edits by what they did', () => {
    expect(describeEdit('splitItem', en)).toBe('Split')
    expect(describeEdit('addItem ×2, moveItem', en)).toBe('Add to timeline ×2, Move')
    expect(describeEdit('setItem', ko)).toBe('클립 변경')
  })

  it('an undo of an edit is "Undo", an undo of that undo is "Redo"', () => {
    expect(describeEdit('Undo: splitItem', en)).toBe('Undo Split')
    expect(describeEdit('Undo: Undo: splitItem', en)).toBe('Redo Split')
    expect(describeEdit('Undo: Undo: Undo: trimItem', en)).toBe('Undo Trim')
    expect(describeEdit('Undo: splitItem', ko)).toBe('자르기 실행 취소')
    expect(describeEdit('Undo: Undo: splitItem', ko)).toBe('자르기 다시 실행')
  })

  it('imports name their files; anything else (an agent’s words) is shown as written', () => {
    expect(describeEdit('Import clip.mp4, bars.mp4', ko)).toBe('미디어 가져오기: clip.mp4, bars.mp4')
    expect(describeEdit('tighten the intro', en)).toBe('tighten the intro')
    expect(describeEdit('Undo: tighten the intro', en)).toBe('Undo tighten the intro')
    expect(describeEdit('splitItem and more', en)).toBe('splitItem and more')
  })

  it('the core’s own labels (looks, control maps) are said in the user’s language', () => {
    expect(describeEdit('Look references: Pixel hero', ko)).toBe('룩 그림 가져오기: Pixel hero')
    expect(describeEdit('Update look Pixel hero', ko)).toBe('룩 업데이트: Pixel hero')
    expect(describeEdit('Undo: Update look Pixel hero', ko)).toBe('룩 업데이트: Pixel hero 실행 취소')
    expect(describeEdit('Update look Pixel hero', en)).toBe('Update look: Pixel hero')
    expect(describeEdit('Look references: 픽셀 영웅', en)).toBe('Look pictures: 픽셀 영웅')
    expect(describeEdit('Control map: pose', ko)).toBe('컨트롤 맵: 포즈')
    expect(describeEdit('Control map: softedge', en)).toBe('Control map: Soft edges')
    expect(describeEdit('Control map', ko)).toBe('컨트롤 맵')
    expect(describeEdit('Control map again', ko)).toBe('컨트롤 맵 다시 만들기')
    expect(describeEdit('Reference picture', ko)).toBe('참고 그림')
    // A look's pin set by hand (an agent's apply_ops) or taken back.
    expect(describeEdit('setLookPin', ko)).toBe('룩 버전 고정')
    expect(describeEdit('removeLookPin', en)).toBe('Unpin look')
    expect(describeEdit('setTechniquePin', ko)).toBe('기법 버전 고정')
    expect(describeEdit('removeTechniquePin', en)).toBe('Unpin technique')
  })

  it('a timeline command of several ops is named by the command, in the words its menu has', () => {
    expect(describeEdit('Ripple delete', en)).toBe('Delete and close the gap')
    expect(describeEdit('Ripple delete', ko)).toBe('지우고 당기기')
    expect(describeEdit('Undo: Detach sound', ko)).toBe('소리 떼어내기 실행 취소')
    for (const name of Object.values(EDIT_NAMES)) expect(describeEdit(name, ko), name).toMatch(/[가-힣]/)
  })

  it('every op the project has a name in words', async () => {
    const { existsSync, readFileSync } = await import('node:fs')
    const { dirname, join } = await import('node:path')
    const file = 'packages/project/src/ops.ts'
    let dir = process.cwd()
    while (!existsSync(join(dir, file)) && dirname(dir) !== dir) dir = dirname(dir)
    const src = readFileSync(join(dir, file), 'utf8')
    const ops = [...new Set([...src.matchAll(/op: '([a-zA-Z]+)'/g)].map((x) => x[1]!))]
    expect(ops.length).toBeGreaterThan(10)
    for (const op of ops) {
      expect(Object.hasOwn(en.history.op, op), op).toBe(true)
      expect(Object.hasOwn(ko.history.op, op), op).toBe(true)
    }
  })

  it('the person at the keyboard is "You"', () => {
    expect(actorName({ kind: 'human', name: 'user' }, en)).toBe('You')
    expect(actorName({ kind: 'human', name: 'user' }, ko)).toBe('나')
    expect(actorName({ kind: 'agent', name: 'Claude Code' }, en)).toBe('Claude Code')
    expect(actorName({ kind: 'agent', name: 'claude-code' }, ko)).toBe('Claude Code')
    // An agent that did not give its name is recorded as "agent": shown as the word, in the user's language.
    expect(actorName({ kind: 'agent', name: 'agent' }, ko)).toBe('에이전트')
  })
})

import { activeRows } from '../src/panels/HistoryPanel'

describe('what is in effect', () => {
  const e = (id: string, undone: boolean, of?: string) => ({ id, undone, undoOf: of ? { entryId: of } : undefined })
  it('an edit that was undone and then redone is in effect again; the undo between is not', () => {
    // edit → Undo (undone by the redo) → Redo
    const list = [e('edit', true), e('undo', true, 'edit'), e('redo', false, 'undo')]
    const on = activeRows(list)
    expect([on.get('edit'), on.get('undo'), on.get('redo')]).toEqual([true, false, true])
  })
  it('an undone edit with nothing after it is not in effect', () => {
    const on = activeRows([e('edit', true), e('undo', false, 'edit')])
    expect([on.get('edit'), on.get('undo')]).toEqual([false, true])
  })
})
