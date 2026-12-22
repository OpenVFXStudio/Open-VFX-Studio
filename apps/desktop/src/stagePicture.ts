// The picture the preview shows, for the studio's scopes: the page asks for a rectangle of its own window and gets it
// back small. Pure here (no electron import) so it is testable; main.ts wires it to `webContents.capturePage`.
export const STAGE_CHANNEL = 'ovs:stage-picture'

/** The widest picture sent: finer than a scope is drawn, small enough to send eight times a second. */
export const STAGE_WIDTH = 384

export type StageRect = { x: number; y: number; width: number; height: number }
export type StagePicture = { width: number; height: number; data: Uint8Array }

/** The rectangle asked for as whole pixels inside a window of `W`×`H`; null when it is none. */
export function stageRect(v: unknown, W: number, H: number): StageRect | null {
  const r = v as Partial<Record<keyof StageRect, unknown>> | null
  const n = [r?.x, r?.y, r?.width, r?.height]
  if (!n.every((x): x is number => typeof x === 'number' && Number.isFinite(x))) return null
  const [x, y, w, h] = n as [number, number, number, number]
  const left = Math.max(0, Math.ceil(x))
  const top = Math.max(0, Math.ceil(y))
  const width = Math.min(Math.floor(W), Math.floor(x + w)) - left
  const height = Math.min(Math.floor(H), Math.floor(y + h)) - top
  return width >= 8 && height >= 8 ? { x: left, y: top, width, height } : null
}

/** A bitmap as Electron gives it (blue, green, red, alpha) as red, green, blue, alpha. */
export function toRgba(bgra: Uint8Array): Uint8Array {
  const out = new Uint8Array(bgra.length)
  for (let i = 0; i + 3 < bgra.length; i += 4) {
    out[i] = bgra[i + 2]!
    out[i + 1] = bgra[i + 1]!
    out[i + 2] = bgra[i]!
    out[i + 3] = 255
  }
  return out
}
