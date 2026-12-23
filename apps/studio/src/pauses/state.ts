// What the list of pauses and ums shows and what is ticked in it (spec: 2026-12-23-pauses). Kept while the window is
// open, so that leaving the panel loses no tick. Nothing here is ticked by itself, and nothing changes the project.
import { useEffect, useState } from 'react'
import { create } from 'zustand'
import { cutTracks, type Sequence } from '@ovs/project'
import { api } from '../api'
import { plainError } from '../errors'
import { t as words } from '../i18n'
import { agentBusy, useStudio, type Job, type StudioState } from '../store'
import { openLibrary } from '../workspace/state'

/** `sounds`: where somebody makes a sound that no word stands for, since speech models leave ums out. */
export type Kind = 'pauses' | 'ums' | 'sounds'
/** Frames; `text` is the um itself. */
export type Found = { start: number; end: number; text?: string; before?: string; after?: string }
/** `noUms`: the files a model listened to for the words alone. */
export type Answer = { tracks: string[]; music: string[]; speaks: boolean; pauses: Found[]; unheard: string[]; language?: string | null; words?: string[]; fillers?: Found[]; sounds?: Found[]; noUms?: string[] }
export type Lists = { lists: Record<string, string[]>; changed: string[] }

/** The shortest pause that is ever listed, in seconds: under it is a breath in a sentence. */
export const SHORTEST = 0.3

type PausesState = {
  kind: Kind
  /** Only while these clips play; null: the whole timeline. */
  clips: string[] | null
  atLeast: number
  breath: number
  ticked: ReadonlySet<string>
  /** The person's choice; null: as it was guessed. */
  language: string | null
  /** The lists changed: ask again. */
  asked: number
}
export const usePauses = create<PausesState>(() => ({ kind: 'pauses', clips: null, atLeast: 0.7, breath: 0.3, ticked: new Set(), language: null, asked: 0 }))
const set = usePauses.setState

/** What a row is known by: its times. After a change of the timeline a row that is where it was keeps its tick. */
export const keyOf = (kind: Kind, r: Found): string => `${kind} ${r.start}-${r.end}`

export function tick(keys: readonly string[], on: boolean): void {
  const next = new Set(usePauses.getState().ticked)
  for (const k of keys) {
    if (on) next.add(k)
    else next.delete(k)
  }
  set({ ticked: next })
}

/** The chosen clips that can be heard. */
export function soundChosen(s: Pick<StudioState, 'currentSequence' | 'sequences' | 'selection' | 'project'>): string[] {
  const seq = s.currentSequence ? s.sequences.get(s.currentSequence) : undefined
  const chosen = new Set(s.selection)
  const heard = (i: Sequence['tracks'][number]['items'][number]) => (i.type === 'clip' ? s.project?.assets[i.asset]?.hasAudio === true : i.type === 'sequence')
  return (seq?.tracks ?? []).flatMap((t) => t.items.filter((i) => chosen.has(i.id) && heard(i)).map((i) => i.id))
}

/** Opens the list on the clips chosen now, or on all. */
export function openPauses(): void {
  const clips = soundChosen(useStudio.getState())
  set({ clips: clips.length ? clips : null })
  openLibrary('pauses')
}

/** The tracks a cut goes through at first: those that follow cuts, but not music, which runs on. */
export function through(seq: Sequence, music: readonly string[]): string[] {
  const plays = (t: Sequence['tracks'][number]) => t.duck !== undefined || music.includes(t.id) || t.items.some((i) => i.type === 'clip' && i.beats === true)
  return cutTracks(seq)
    .filter((t) => !plays(t))
    .map((t) => t.id)
}

const WAIT_MS = 200
const ended = (j: Job) => j.state !== 'queued' && j.state !== 'running'

/** What the core found; the last answer stays while the next is on its way (`fresh` false: it is about an older timeline). */
export function useFound(): { found: Answer | null; fresh: boolean; failed: string | null } {
  const { clips, language, asked } = usePauses()
  const seq = useStudio((s) => (s.currentSequence ? s.sequences.get(s.currentSequence) : undefined))
  const fps = useStudio((s) => s.project?.fps ?? 30)
  // A speech model may have heard a file.
  const jobs = useStudio((s) => s.jobs.filter((j) => j.kind === 'generate' && ended(j)).length)
  const [got, setGot] = useState<{ seq: Sequence; answer: Answer | null; failed: string | null } | null>(null)
  // A file was swapped or taken away: other sound.
  const assets = useStudio((s) => s.project?.assets)
  useEffect(() => {
    if (!seq) return setGot(null)
    let live = true
    // Clips that are gone since are no longer asked for.
    const there = new Set(seq.tracks.flatMap((t) => t.items.map((i) => i.id)))
    const some = clips?.filter((c) => there.has(c))
    if (clips && some!.length < clips.length) return set({ clips: some!.length ? some! : null })
    const q = new URLSearchParams({ sequence: seq.id, min: String(Math.max(1, Math.round(SHORTEST * fps))), fillers: '1' })
    if (some) q.set('clips', some.join(','))
    if (language) q.set('language', language)
    const wait = setTimeout(() => {
      api
        .get<Answer>(`/api/audio/pauses?${q}`)
        .then((answer) => {
          if (!live) return
          setGot({ seq, answer, failed: null })
          const all = new Set([...answer.pauses.map((r) => keyOf('pauses', r)), ...(answer.fillers ?? []).map((r) => keyOf('ums', r)), ...(answer.sounds ?? []).map((r) => keyOf('sounds', r))])
          const kept = [...usePauses.getState().ticked].filter((k) => all.has(k))
          if (kept.length < usePauses.getState().ticked.size) set({ ticked: new Set(kept) })
        })
        .catch((e: unknown) => live && setGot({ seq, answer: null, failed: plainError(e, words()) }))
    }, WAIT_MS)
    return () => {
      live = false
      clearTimeout(wait)
    }
  }, [seq, fps, clips, language, asked, jobs, assets])
  return { found: got?.answer ?? null, fresh: got !== null && got.seq === seq && !!got.answer, failed: got?.failed ?? null }
}

/** The lists of ums, one for each language. */
export function useLists(): { lists: Lists | null; save(language: string, words: string[] | null): Promise<void> } {
  const [lists, setLists] = useState<Lists | null>(null)
  useEffect(() => {
    let live = true
    api
      .get<Lists>('/api/audio/fillers')
      .then((l) => live && setLists(l?.lists ? l : null))
      .catch(() => {})
    return () => {
      live = false
    }
  }, [])
  const save = async (language: string, list: string[] | null) => {
    try {
      setLists(await api.put<Lists>('/api/audio/fillers', { language, words: list }))
      set((s) => ({ asked: s.asked + 1 }))
    } catch (e) {
      useStudio.getState().showToast(plainError(e, words()))
    }
  }
  return { lists, save }
}

export const useHeld = (): boolean => useStudio(agentBusy)
