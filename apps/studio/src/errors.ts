// What went wrong, in plain words (DESIGN.md §0, §7). Everything that shows a failure to the person goes through here:
// the core's text ("400 Invalid: op 0 …") is for the log, and behind Details where the sentence alone does not say what
// happened. `test/errors.test.tsx` fails when another file shows an error's own message.
import { ApiError } from './api'
import { downloadText, type Download } from './downloadSize'
import type { Messages } from './i18n'
import { formats } from './i18n/format'

/** A refusal with the core's code, whatever brought it (an op batch, a request, the recorder). */
export type Refused = { code: string; message: string; name?: string; needGb?: number; freeGb?: number; python?: boolean; missing?: unknown; /** `NeedsModel`: the model, and what an install of it fetches. */ modelName?: string; download?: Download }

/** An error whose message is already a sentence for the person. */
export class Said extends Error {}

/** The numbers are Windows': 112 is full, 5 and 32 not allowed or in use; 3, 21, 53 and 67 a folder, drive or network place not there. */
const DISK_FULL = /os error (112|39|28)\b|No space left|ENOSPC/i
const NO_ACCESS = /os error (5|13|32|33)\b|EACCES|EPERM|EBUSY/
const NOT_THERE = /os error (3|21|53|67)\b/

const fileName = (path: string): string => path.split(/[\\/]/).filter(Boolean).at(-1) ?? path

/** The sentence for what a program's output says went wrong (a job's error), or null when it names nothing known.
 *  `retry`: a Retry button stands beside it, so it does not say "try again" too. */
export function knownCause(text: string, m: Messages, retry = false): string | null {
  const w = retry ? { ...m.errors, ...m.errors.byRetry } : m.errors
  if (DISK_FULL.test(text)) return w.diskFull
  if (/out of memory|OutOfMemory/i.test(text)) return w.gpuMemory
  if (/^run \S+ has ended$/.test(text)) return w.agentLeft
  if (/the noise is not removed yet from/.test(text)) return m.noise.exportNotCleaned
  if (/the frames in between are not made yet/.test(text)) return m.properties.smooth.exportNotYet
  // ffmpeg names the file after what is wrong with it.
  const file = /Error opening input file ([^\n]+?)\.?\s*(?:\n|Error opening|$)/.exec(text)?.[1]
  if (file) return /No such file/i.test(text) ? w.fileGone(fileName(file)) : /Invalid data found/i.test(text) ? w.fileUnreadable(fileName(file)) : null
  const elsewhere = /the package "([^"]+)" is left out, and nothing was installed/.exec(text)
  if (elsewhere) return w.notFromNpm(elsewhere[1]!)
  if (NO_ACCESS.test(text) || /Permission denied/i.test(text)) return w.noAccess
  if (NOT_THERE.test(text)) return w.gone
  return null
}

/** The core's refusals about the models' folder and about room for an install; null for others. */
function aboutStorage({ code, name, needGb, freeGb, python }: Refused, m: Messages): string | null {
  const s = m.storage
  if (code === 'NotEnoughDisk') {
    if (name === undefined || needGb === undefined || freeGb === undefined) return null
    const gb = (n: number) => formats().gb(n, n < 10 ? 1 : 0)
    return (python ? s.noRoomPython : s.noRoom)(name, gb(needGb), gb(freeGb))
  }
  const why = code.startsWith('ModelsMove.') ? code.slice('ModelsMove.'.length) : null
  if (why !== null) return Object.hasOwn(s.why, why) ? formats().sentences([s.stopped, s.why[why as keyof typeof s.why]]) : null
  return Object.hasOwn(s.refused, code) ? s.refused[code as keyof typeof s.refused] : null
}

/** The sentence for a refusal, or null when only the general one fits. */
export function known(r: Refused, m: Messages): string | null {
  const { code, message } = r
  const w = m.errors
  const storage = aboutStorage(r, m)
  if (storage) return storage
  // What the disk said, whatever the code.
  if (DISK_FULL.test(message)) return w.diskFull
  const folder = /^the folder (.+) cannot be made: /.exec(message)
  if (folder) return w.noFolder(folder[1]!)
  if (NO_ACCESS.test(message)) return w.noAccess
  if (NOT_THERE.test(message)) return w.gone
  if (code === 'Locked') {
    const track = /track (.+) \([^()]*\) is locked/.exec(message)
    if (track) return m.timeline.trackLocked(track[1]!)
    return /is locked by agent /.test(message) ? w.agentHolds : w.heldElsewhere
  }
  if (code === 'NotFound') {
    const dir = /^no project at (.+)$/.exec(message)
    return dir ? w.noProjectThere(fileName(dir[1]!)) : w.gone
  }
  if (code === 'Invalid') {
    const gone = /^no such file: (.+)$/m.exec(message)
    if (gone) return w.fileGone(fileName(gone[1]!))
    const unread = /^cannot read media (.+?): /m.exec(message)
    if (unread) return w.fileUnreadable(fileName(unread[1]!))
    const lut = /([^\\/]+\.cube)(: | cannot be read)/i.exec(message)
    if (lut) return lut[2] !== ': ' ? w.fileGone(lut[1]!) : /1D LUT/.test(message) ? w.lut1d(lut[1]!) : w.lutBroken(lut[1]!)
    return null
  }
  if (code === 'NeedsModel' && r.modelName && r.download) return w.needsModel(r.modelName, downloadText(r))
  // A pipeline's, a technique's or a recipe's code: nothing can be installed for it.
  if (code === 'PipelineImports' && Array.isArray(r.missing)) return w.noPackage(formats().list(r.missing.map(String)))
  return Object.hasOwn(w.code, code) ? w.code[code as keyof typeof w.code] : null
}

/** The technical text behind the last general sentences, newest first: what Details shows. */
let behind: { said: string; text: string }[] = []

/** The technical text behind `shown` (a toast, a line in a dialog), or null when it says enough by itself. */
export const technicalOf = (shown: string): string | null => behind.find((b) => shown.includes(b.said))?.text ?? null

function general(said: string, text: string): string {
  behind = [{ said, text }, ...behind.filter((b) => b.said !== said)]
  return said
}

/** A refusal said plainly; its technical text goes to the log. */
export function plainRefusal(r: Refused, m: Messages): string {
  const text = `${r.code}: ${r.message}`
  console.error('OVS refused:', text)
  return known(r, m) ?? general(r.code === 'Invalid' ? m.errors.invalid : m.errors.general, text)
}

/** Any failure said plainly: what happened and what to do. The technical text goes to the log. */
export function plainError(e: unknown, m: Messages): string {
  if (e instanceof Said) return e.message
  if (e instanceof ApiError) return plainRefusal(e.error, m)
  const text = e instanceof Error ? `${e.name}: ${e.message}` : String(e)
  console.error('OVS failed:', text)
  // `fetch` throws a TypeError when nothing answers.
  if (e instanceof TypeError && /fetch|network/i.test(e.message)) return m.errors.unreachable
  return general(m.errors.general, text)
}

/** The core's refusal of a model install or removal in the user's language, or null for
 *  one it has no words for. `versionAsked`: an install that named a version (`Invalid` then means it is not offered). */
export function storeRefusal(e: unknown, m: Messages, versionAsked = false): string | null {
  const code = e instanceof ApiError ? e.error.code : ''
  if (code === 'Invalid' && versionAsked) return m.modelStore.refused.version
  if (code === 'UnsupportedHere' || code === 'AlreadyInstalled' || code === 'Busy' || code === 'RepoMoved') return m.modelStore.refused[code]
  if (Object.hasOwn(m.collection.refused, code)) return m.collection.refused[code]!
  return null
}
