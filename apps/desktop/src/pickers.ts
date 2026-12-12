// The studio's file pickers: the page asks over IPC (through the preload), the main process shows the system dialog.
// Pure here (no electron import) so the options are testable; main.ts wires them to `dialog`. Titles are in the
// language the studio asked in (`lang`, English when unknown).
import { shellText } from './language.js'
export const PICK_CHANNEL = 'ovs:pick'
/** Shows a file in Explorer / Finder (a finished render). */
export const REVEAL_CHANNEL = 'ovs:reveal'

export type PickRequest = ({ kind: 'newProject' } | { kind: 'openProject' } | { kind: 'importMedia' } | { kind: 'addonFile' } | { kind: 'renderTo'; defaultPath?: string } | { kind: 'styleFile' } | { kind: 'styleTo'; defaultPath?: string }) & { lang?: string }

/** Video, audio and image types ffmpeg reads; "All files" stays available. */
export const MEDIA_EXTENSIONS = ['mp4', 'mov', 'mkv', 'webm', 'avi', 'm4v', 'mxf', 'mp3', 'wav', 'm4a', 'aac', 'flac', 'ogg', 'opus', 'png', 'jpg', 'jpeg', 'webp', 'gif', 'tif', 'tiff', 'bmp']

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
          filters: [{ name: s.mediaFilter, extensions: MEDIA_EXTENSIONS }, { name: s.allFiles, extensions: ['*'] }],
        },
      }
    case 'addonFile':
      return {
        type: 'open',
        options: { title: s.addonFile, properties: ['openFile'], filters: [{ name: s.addonFilter, extensions: ['safetensors'] }, { name: s.allFiles, extensions: ['*'] }] },
      }
    case 'renderTo': {
      const d = (r as { defaultPath?: unknown }).defaultPath
      return { type: 'save', options: { title: s.renderVideo, ...(typeof d === 'string' && d ? { defaultPath: d } : {}), filters: [{ name: s.mp4Filter, extensions: ['mp4'] }] } }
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
