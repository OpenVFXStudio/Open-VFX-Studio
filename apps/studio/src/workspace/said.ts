// What is said in the files (GET /api/media/said): the places a search finds, and listening to the files nobody has
// heard yet with a speech model that is installed (POST /api/generate with `wordsOf: "file"`, or `"ums"`: with the ums).
import { useEffect, useState } from 'react'
import { create } from 'zustand'
import { api } from '../api'
import { plainError } from '../errors'
import { t as words } from '../i18n'
import type { ModelInfo } from '../panels/GeneratePanel'
import { HUMAN, useStudio, type Job } from '../store'

/** One place: seconds of the file. The sentence is `before` + `found` + `after`; `inSec`–`outSec` is what goes on the timeline. */
export type Place = { asset: string; name: string; startSec: number; endSec: number; before: string; found: string; after: string; inSec: number; outSec: number }
export type Said = { found: Place[]; total: number; withoutWords: string[] }

const ASK_AFTER_MS = 200
const ended = (j: Job) => j.state !== 'queued' && j.state !== 'running'

/** What was found for `text`; the last answer stays while the next is on its way, null for none yet or no words. */
export function useSaid(text: string): Said | null {
  const q = text.trim()
  const dir = useStudio((s) => s.dir)
  // Asked again when a file comes or goes, or a model may have heard one.
  const files = useStudio((s) => Object.keys(s.project?.assets ?? {}).length)
  const heard = useStudio((s) => s.jobs.filter((j) => j.kind === 'generate' && ended(j)).length)
  const [said, setSaid] = useState<{ dir: string | null; r: Said } | null>(null)
  useEffect(() => {
    if (!q) return setSaid(null)
    let live = true
    const wait = setTimeout(() => {
      api
        .get<Said>(`/api/media/said?q=${encodeURIComponent(q)}`)
        .then((r) => live && setSaid(Array.isArray(r?.found) ? { dir, r } : null))
        // The files are found by name all the same.
        .catch(() => live && setSaid(null))
    }, ASK_AFTER_MS)
    return () => {
      live = false
      clearTimeout(wait)
    }
  }, [q, dir, files, heard])
  return q && said?.dir === dir ? said.r : null
}

/** The listening asked for in this window. */
const useListening = create<{ jobs: string[] }>(() => ({ jobs: [] }))

/** How many files are still being listened to. */
export function useListeningTo(): number {
  const mine = useListening((s) => s.jobs)
  return useStudio((s) => s.jobs.filter((j) => mine.includes(j.id) && !ended(j)).length)
}

/** Has `model` listen to each of `files`, for the ums too (`'ums'`) or not; nothing goes on the timeline. */
export async function listenTo(files: readonly string[], model: ModelInfo, wordsOf: 'file' | 'ums' = 'file'): Promise<void> {
  const input = model.inputs.find((i) => i.type === 'asset')
  if (!input) return
  try {
    for (const file of files) {
      const job = await api.post<Job>('/api/generate', { model: model.id, inputs: { [input.id]: file }, wordsOf, actor: HUMAN })
      useListening.setState((s) => ({ jobs: [...s.jobs, job.id] }))
      useStudio.setState((s) => ({ jobs: s.jobs.some((x) => x.id === job.id) ? s.jobs : [...s.jobs, job] }))
    }
  } catch (e) {
    useStudio.getState().showToast(plainError(e, words()))
  }
}
