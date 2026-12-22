// What went wrong, in the user's language, for the core's codes that say what this computer lacks. Other refusals keep the
// core's own words.
import { ApiError } from './api'
import type { Messages } from './i18n'

/** The sentence for a refusal of the core, or null when there is none for it. */
export function known(code: string | undefined, message: string, m: Messages): string | null {
  if (code === 'NoEncoder') return m.errors.code.NoEncoder
  // The same code is used for Chrome and others: this sentence is ffmpeg's.
  if (code === 'MissingTool' && /^ff(mpeg|probe) not found/.test(message)) return m.errors.code.MissingTool
  return null
}

/** Any failure, for a toast. */
export function plainError(e: unknown, m: Messages): string {
  return e instanceof ApiError ? (known(e.error.code, e.error.message, m) ?? e.error.message) : String(e)
}
