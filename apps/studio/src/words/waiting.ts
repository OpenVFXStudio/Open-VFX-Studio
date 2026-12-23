// Words typed into a field that was taken away before they were saved: another timeline or project opened (here, by an
// agent or in another window), or an agent was at work. They go where they were typed, never where the same place is
// now: at once where that can be, else as soon as the agent is done or their project is open again.
import { useEffect, useRef } from 'react'
import { agentBusy, useStudio, type StudioState } from '../store'
import { edit, lineNow } from './edit'
import { setText } from './lines'
import { setSceneProps } from './sceneText'

/** A caption, or with `prop` a text of a scene. */
type Field = { item: string; prop?: string }
type Words = Field & { dir: string; sequence: string; text: string }

let waiting: Words[] = []
const same = (a: Words, b: Words) => a.dir === b.dir && a.sequence === b.sequence && a.item === b.item && a.prop === b.prop

/** The project and the timeline a field is on: part of its key, for a copy of a project has the same ids. */
export const placeOf = (s: Pick<StudioState, 'dir' | 'currentSequence'>): string => `${s.dir}\n${s.currentSequence}`

function put({ sequence, item, prop, text }: Words): void {
  if (prop !== undefined) setSceneProps(item, { [prop]: text }, undefined, sequence)
  else
    edit(
      (s) => {
        const l = lineNow(s, item)
        return l ? setText(s, l, text) : null
      },
      undefined,
      sequence,
    )
}

function bring(): void {
  const s = useStudio.getState()
  if (!waiting.length || agentBusy(s)) return
  const here = waiting.filter((w) => w.dir === s.dir && s.sequences.has(w.sequence))
  waiting = waiting.filter((w) => !here.includes(w))
  here.forEach(put)
}
// A moment later: a project that opens is there in two steps.
useStudio.subscribe((s, was) => {
  if (waiting.length && (s.dir !== was.dir || s.sequences !== was.sequences || s.agentWork !== was.agentWork)) queueMicrotask(bring)
})

/** For a field whose key says its place. `left`: the words in it that are not saved, null for none. */
export function useWordsKept(field: Field, left: () => string | null): void {
  const now = useRef(left)
  now.current = left
  useEffect(() => {
    const { dir, currentSequence: sequence } = useStudio.getState()
    return () => {
      const text = now.current()
      if (text === null || dir === null || sequence === null) return
      const w = { ...field, dir, sequence, text }
      waiting = [...waiting.filter((x) => !same(x, w)), w]
      bring()
    }
    // The field is the same one as long as it is there.
  }, [])
}

/** Tests: nothing waits. */
export const forgetWords = (): void => void (waiting = [])
