// Times as the timeline writes them: whole seconds, then the frame within the second after a colon.
const pad = (n: number) => String(n).padStart(2, '0')

const parts = (frame: number, fps: number) => {
  const s = Math.floor(frame / fps + 1e-6)
  return { h: Math.floor(s / 3600), m: Math.floor(s / 60) % 60, s: s % 60, f: Math.max(0, Math.floor(frame - s * fps + 1e-6)) }
}

/** The playhead's time code: hours, minutes, seconds, frames ("00:00:12:13"). */
export function timeCode(frame: number, fps: number): string {
  const p = parts(frame, fps)
  return `${pad(p.h)}:${pad(p.m)}:${pad(p.s)}:${pad(p.f)}`
}

/** A tick's label on the ruler: "01:05", with the hour only from the first hour on, and the frame where ticks are
 *  closer than a second. */
export function rulerLabel(frame: number, fps: number, frames: boolean): string {
  const p = parts(frame, fps)
  return `${p.h ? `${p.h}:` : ''}${pad(p.m)}:${pad(p.s)}${frames ? `:${pad(p.f)}` : ''}`
}

/** A length as short as it goes: seconds and frames "1:05", from a minute on "1:02:05". */
export function shortTime(frames: number, fps: number): string {
  const p = parts(Math.abs(frames), fps)
  const min = p.h * 60 + p.m
  return min ? `${min}:${pad(p.s)}:${pad(p.f)}` : `${p.s}:${pad(p.f)}`
}
/** How far something moved: "+1:05", "−0:12", "0:00". */
export const signedTime = (frames: number, fps: number): string => `${frames > 0 ? '+' : frames < 0 ? '−' : ''}${shortTime(frames, fps)}`
