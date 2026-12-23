// The studio's file pickers: the page asks over IPC (through the preload), the main process shows the system dialog.
// Pure here (no electron import) so the options are testable; main.ts wires them to `dialog`. Titles are in the
// language the studio asked in (`lang`, English when unknown).
import path from 'node:path'
import { shellText } from './language.js'
export const PICK_CHANNEL = 'ovs:pick'
/** Shows a file in Explorer / Finder (a finished render). */
export const REVEAL_CHANNEL = 'ovs:reveal'

export type PickRequest = ({ kind: 'newProject' } | { kind: 'openProject' } | { kind: 'importMedia' } | { kind: 'findMedia'; name?: string } | { kind: 'subtitleFile' } | { kind: 'subtitlesTo'; defaultPath?: string } | { kind: 'addonFile' } | { kind: 'lutFile' } | { kind: 'modelsFolder' } | { kind: 'renderTo'; defaultPath?: string; format?: string } | { kind: 'styleFile' } | { kind: 'styleTo'; defaultPath?: string }) & { lang?: string }

/** Video, audio and image types ffmpeg reads; "All files" stays available. */
export const MEDIA_EXTENSIONS = ['mp4', 'mov', 'mkv', 'webm', 'avi', 'm4v', 'mxf', 'mp3', 'wav', 'm4a', 'aac', 'flac', 'ogg', 'opus', 'png', 'jpg', 'jpeg', 'webp', 'gif', 'tif', 'tiff', 'bmp']
export const SUBTITLE_EXTENSIONS = ['srt', 'vtt']

/** The file type of an export format; H.264 and H.265 are MP4. */
const EXPORT_TYPES: Record<string, string> = { prores: 'mov', gif: 'gif', wav: 'wav', m4a: 'm4a' }

export type DialogPlan =
  | { type: 'open'; options: { title: string; properties: ('openDirectory' | 'createDirectory' | 'openFile' | 'multiSelections')[]; filters?: { name: string; extensions: string[] }[] } }
  | { type: 'save'; options: { title: string; defaultPath?: string; filters: { name: string; extensions: string[] }[] } }

/** Which dialog a request opens; null for a request the page should not be able to make. */
export function dialogPlan(req: unknown): DialogPlan | null {
  const r = req as Partial<PickRequest> | null
  const s = shellText(r?.lang)
  switch (r?.kind) {
    case 'newProject':
      return { type: 'open', options: { title: s.newProject, properties: ['openDirectory', 'createDirectory'] } }
    case 'openProject':
      return { type: 'open', options: { title: s.openProject, properties: ['openDirectory'] } }
    case 'importMedia':
      return {
        type: 'open',
        options: {
          title: s.importMedia,
          properties: ['openFile', 'multiSelections'],
          // A subtitle file becomes captions; the filter's name stays about media.
          filters: [{ name: s.mediaFilter, extensions: [...MEDIA_EXTENSIONS, ...SUBTITLE_EXTENSIONS] }, { name: s.allFiles, extensions: ['*'] }],
        },
      }
    case 'findMedia': {
      const name = (r as { name?: unknown }).name
      return {
        type: 'open',
        options: {
          title: typeof name === 'string' && name ? `${s.findMedia}: ${name}` : s.findMedia,
          properties: ['openFile'],
          filters: [{ name: s.mediaFilter, extensions: MEDIA_EXTENSIONS }, { name: s.allFiles, extensions: ['*'] }],
        },
      }
    }
    case 'subtitleFile':
      return {
        type: 'open',
        options: { title: s.subtitleFile, properties: ['openFile'], filters: [{ name: s.subtitleFilter, extensions: SUBTITLE_EXTENSIONS }, { name: s.allFiles, extensions: ['*'] }] },
      }
    case 'subtitlesTo': {
      const d = (r as { defaultPath?: unknown }).defaultPath
      return { type: 'save', options: { title: s.subtitlesTo, ...(typeof d === 'string' && d ? { defaultPath: d } : {}), filters: [{ name: 'SubRip (.srt)', extensions: ['srt'] }, { name: 'WebVTT (.vtt)', extensions: ['vtt'] }] } }
    }
    case 'addonFile':
      return {
        type: 'open',
        options: { title: s.addonFile, properties: ['openFile'], filters: [{ name: s.addonFilter, extensions: ['safetensors'] }, { name: s.allFiles, extensions: ['*'] }] },
      }
    case 'lutFile':
      return { type: 'open', options: { title: s.lutFile, properties: ['openFile', 'multiSelections'], filters: [{ name: s.lutFilter, extensions: ['cube'] }] } }
    case 'modelsFolder':
      return { type: 'open', options: { title: s.modelsFolder, properties: ['openDirectory', 'createDirectory'] } }
    case 'renderTo': {
      const { defaultPath: d, format } = r as { defaultPath?: unknown; format?: unknown }
      const ext = typeof format === 'string' && Object.hasOwn(EXPORT_TYPES, format) ? EXPORT_TYPES[format] : null
      const filter = ext ? { name: ext.toUpperCase(), extensions: [ext] } : { name: s.mp4Filter, extensions: ['mp4'] }
      return { type: 'save', options: { title: s.renderVideo, ...(typeof d === 'string' && d ? { defaultPath: d } : {}), filters: [filter] } }
    }
    case 'styleFile':
      return { type: 'open', options: { title: s.importStyle, properties: ['openFile'], filters: [{ name: s.styleFilter, extensions: ['ovsstyle'] }] } }
    case 'styleTo': {
      const d = (r as { defaultPath?: unknown }).defaultPath
      return { type: 'save', options: { title: s.exportStyle, ...(typeof d === 'string' && d ? { defaultPath: d } : {}), filters: [{ name: s.styleFilter, extensions: ['ovsstyle'] }] } }
    }
    default:
      return null
  }
}

/**
 * What to show in Explorer / Finder for a reveal request from the page: the file itself when it exists, else the nearest
 * existing folder above it (a render the user moved or deleted still opens where it was). Null for anything that is not
 * an absolute path string (relative paths, URLs, other types) or when nothing along the path exists.
 */
export function revealTarget(p: unknown, exists: (p: string) => boolean): string | null {
  if (typeof p !== 'string' || !p || p.includes('\0') || /^[a-z][a-z0-9+.-]+:\/\//i.test(p)) return null
  if (!path.win32.isAbsolute(p) && !path.posix.isAbsolute(p)) return null
  const api = path.win32.isAbsolute(p) ? path.win32 : path.posix
  let cur = p
  for (;;) {
    if (exists(cur)) return cur
    const up = api.dirname(cur)
    if (up === cur) return null
    cur = up
  }
}
