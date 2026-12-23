// Subtitle files (Open-VFX-Studio-dev specs/2026-12-23-subtitle-files.md): brought in as captions, and saved from them. The
// core reads and writes them; a file whose letters it had to guess is shown first (ReadAsDialog).
import { create } from 'zustand'
import { api } from '../api'
import { baseName, hasPickers, pick } from '../desktop'
import { plainError } from '../errors'
import { t } from '../i18n'
import { HUMAN, useStudio } from '../store'
import { note } from '../timeline/act'
import { openLibrary } from '../workspace/state'

export const isSubtitles = (path: string): boolean => /\.(srt|vtt)$/i.test(path)

/** How letters were written before Unicode: the core's names for them. */
export const OLD_LETTERS = ['korean', 'japanese', 'chinese', 'chinese-traditional', 'western'] as const
export type OldLetters = (typeof OLD_LETTERS)[number]

/** What the core sees in a file. `sure`: no guess was needed. */
export type Seen = { name: string; encoding: string; sure: boolean; lines: number; first: string[] }

export const readSubtitles = (path: string, encoding?: OldLetters): Promise<Seen> => api.post('/api/subtitles/read', { path, ...(encoding ? { encoding } : {}) })

export type Asked = { path: string; seen: Seen; answer(encoding: OldLetters | null): void }
export const useAsked = create<{ asked: Asked | null }>(() => ({ asked: null }))

const ask = (path: string, seen: Seen): Promise<OldLetters | null> =>
  new Promise((resolve) => {
    useAsked.getState().asked?.answer(null)
    useAsked.setState({
      asked: {
        path,
        seen,
        answer: (encoding) => {
          useAsked.setState({ asked: null })
          resolve(encoding)
        },
      },
    })
  })

/** Puts the files' lines on the timeline shown, their time 0 at frame `at`, and shows the Captions panel. */
export async function bringIn(paths: readonly string[], at = 0): Promise<boolean> {
  let done = false
  for (const path of paths) {
    try {
      const seen = await readSubtitles(path)
      const encoding = seen.sure ? undefined : await ask(path, seen)
      if (encoding === null) continue
      const sequence = useStudio.getState().currentSequence
      await api.post('/api/subtitles/import', { path, at, actor: HUMAN, ...(sequence ? { sequence } : {}), ...(encoding ? { encoding } : {}) })
      done = true
    } catch (err) {
      useStudio.getState().showToast(plainError(err, t()))
    }
  }
  if (done) openLibrary('captions')
  return done
}

export async function chooseSubtitles(): Promise<void> {
  const st = useStudio.getState()
  if (!hasPickers()) return st.setPathPrompt('import')
  const paths = await pick({ kind: 'subtitleFile', lang: st.lang })
  if (paths.length) await bringIn(paths)
}

/** Saves the captions of the timeline shown, or of one of its tracks. */
export async function saveSubtitles(track: string | null): Promise<void> {
  const st = useStudio.getState()
  const name = `${(st.project?.name ?? '').replace(/[<>:"/\\|?*]/g, '-').trim() || 'video'}.srt`
  let path = name
  if (hasPickers()) {
    const sep = st.dir?.includes('\\') ? '\\' : '/'
    const [p] = await pick({ kind: 'subtitlesTo', defaultPath: st.dir ? st.dir.replace(/[\\/]+$/, '') + sep + name : name, lang: st.lang })
    if (!p) return
    path = p
  }
  try {
    // The system's dialog has asked before it gives the name of a file that is there.
    const r = await api.post<{ path: string }>('/api/subtitles/export', {
      path,
      actor: HUMAN,
      replace: hasPickers(),
      ...(st.currentSequence ? { sequence: st.currentSequence } : {}),
      ...(track ? { tracks: [track] } : {}),
    })
    note(t().subtitles.saved(baseName(r.path)))
  } catch (err) {
    useStudio.getState().showToast(plainError(err, t()))
  }
}
