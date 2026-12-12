// What the recorder writes (Open-VFX-Studio-dev specs/2026-12-09-recording-design.md): Matroska/WebM always (streamable,
// so an interrupted file is still readable); the best video codec this Chromium records, audio Opus; bitrates.
import type { SourceKind } from './bridge'

export type Codec = { mime: string; ext: 'mkv' | 'webm' }

/** Tried in this order: H.264 (hardware) in Matroska, VP9, VP8. */
export const VIDEO_CODECS: readonly Codec[] = [
  { mime: 'video/x-matroska;codecs=avc1', ext: 'mkv' },
  { mime: 'video/webm;codecs=vp9', ext: 'webm' },
  { mime: 'video/webm;codecs=vp8', ext: 'webm' },
]
export const AUDIO: Codec = { mime: 'audio/webm;codecs=opus', ext: 'webm' }

export const WEBCAM_BPS = 4_000_000
export const AUDIO_BPS = 160_000
/** Each recorder hands over a chunk every second. */
export const CHUNK_MS = 1000

/** The first video codec the recorder supports; throws {code: 'NoCodec'} when there is none. */
export function pickVideo(isSupported: (mime: string) => boolean): Codec {
  const c = VIDEO_CODECS.find((v) => isSupported(v.mime))
  if (!c) throw { code: 'NoCodec', message: 'This computer cannot record video in any format OVS uses (H.264, VP9 or VP8).' }
  return c
}

/** 12 Mbps at 1920×1080, scaled by the picture's area, kept within 4–40 Mbps. */
export function screenBitrate(width: number, height: number): number {
  const bps = (12e6 * width * height) / (1920 * 1080)
  return Math.round(Math.min(40e6, Math.max(4e6, bps)))
}

/** The raw file a source is streamed into: `<screen|sound|webcam|mic>.rec.<ext>`. */
export const rawFile = (kind: SourceKind, ext: Codec['ext']): string => `${kind === 'systemSound' ? 'sound' : kind}.rec.${ext}`
