// How loud the whole video is (the render's own mix, measured by the core: /api/audio/mix), and how loud the export is
// made (settings.loudnessLufs / asMixed).
import type { Op } from '@ovs/project'
import { useEffect, useRef, useState } from 'react'
import { api } from '../api'
import { useStudio } from '../store'

/** `lufs` null: nothing is heard. */
export type Reading = { lufs: number | null; truePeak: number }
type Answer = { target: number | null } & (({ state: 'ready' } & Reading) | { state: 'making'; job: string } | { state: 'none' })
export type Measure = {
  /** The last one of this sequence. */
  reading: Reading | null
  /** Whether the sound was changed after it. */
  old: boolean
  /** 'failed': the last try found nothing out. */
  state: 'idle' | 'measuring' | 'failed'
}

/** Edits come in bursts, and the core has to have this one first. */
const WAIT_MS = 400
const ASK_MS = 500

/** The reading of a sequence, asked for again after every edit (a known one is found again at once: an undo has it). */
export function useLoudness(sequence: string): Measure & { measure: () => void } {
  const project = useStudio((s) => s.project)
  const sequences = useStudio((s) => s.sequences)
  const [m, setM] = useState<Measure>({ reading: null, old: false, state: 'idle' })
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined)
  const turn = useRef(0)
  /** Follows a measurement to its end; an answer after a newer question is dropped. */
  const ask = (how: () => Promise<Answer>, asked: boolean) => {
    const mine = ++turn.current
    clearTimeout(timer.current)
    const step = (q: () => Promise<Answer>, waiting: boolean) =>
      void q().then(
        (a) => {
          if (mine !== turn.current) return
          if (a.state === 'ready') setM({ reading: { lufs: a.lufs, truePeak: a.truePeak }, old: false, state: 'idle' })
          else if (a.state === 'making') {
            setM((o) => ({ ...o, old: !!o.reading, state: 'measuring' }))
            timer.current = setTimeout(() => step(read, true), ASK_MS)
          } else setM((o) => ({ ...o, old: !!o.reading, state: waiting ? 'failed' : 'idle' }))
        },
        () => mine === turn.current && setM((o) => ({ ...o, old: !!o.reading, state: asked ? 'failed' : 'idle' })),
      )
    step(how, false)
  }
  // Another sequence's reading says nothing of this one.
  useEffect(() => setM({ reading: null, old: false, state: 'idle' }), [sequence])
  const read = () => api.get<Answer>(`/api/audio/mix?sequence=${encodeURIComponent(sequence)}`)
  useEffect(() => {
    // What is known is of the sound before this edit.
    turn.current++
    clearTimeout(timer.current)
    timer.current = setTimeout(() => ask(read, false), WAIT_MS)
    return () => {
      turn.current++
      clearTimeout(timer.current)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [project, sequences, sequence])
  return { ...m, measure: () => ask(() => api.post<Answer>('/api/audio/mix', { sequence }), true) }
}

/** The places a video goes to and the loudness they play at; null: as loud as the mix is. */
export const TARGETS = [
  ['youtube', -14],
  ['podcast', -16],
  ['tv', -23],
  ['asMixed', null],
] as const
export const loudnessOps = (lufs: number | null): Op[] => [{ op: 'setLoudness', lufs }]
