// The mark that moves (the agent's orb): at rest the still picture, at work the light going round, done the short sign, then
// rest again. Each move is a sheet of pictures (12 in a row) that slides behind a window one picture big. It slides by
// transform alone, so the page neither paints nor lays out for it, and only while it is seen.
import { lessMotion } from '../ui/motion'

export type Sign = 'rest' | 'working' | 'done'
export type Sheet = { frames: number; seconds: number }
export const COLUMNS = 12
/** The sheets as they are made with the mark: 30 pictures a second, the first and the last one the mark at rest. */
export const SHEETS: Record<'working' | 'done', Sheet> = {
  working: { frames: 120, seconds: 4 },
  done: { frames: 27, seconds: 0.9 },
}
/** When the work ends in the middle of a lap, the light runs home in at most this long: no jump. */
const HOME = 0.45

/** Where the sheet stands for each picture: the last keyframe only closes the time of the last picture. */
export function steps({ frames }: Sheet): Keyframe[] {
  const rows = Math.ceil(frames / COLUMNS)
  const at = (i: number) => `translate(${(-(i % COLUMNS) * 100) / COLUMNS}%, ${(-Math.floor(i / COLUMNS) * 100) / rows}%)`
  return [...Array.from({ length: frames }, (_, i) => ({ transform: at(i), offset: i / frames, easing: 'steps(1)' })), { transform: at(frames - 1), offset: 1 }]
}

/** The sheet's size when one of its pictures fills the box. */
export const sheetSize = ({ frames }: Sheet) => ({ width: `${COLUMNS * 100}%`, height: `${Math.ceil(frames / COLUMNS) * 100}%` })

/** `el` holds `img[data-sheet=working]` and `img[data-sheet=done]` (their file in `data-src`: read when first needed). */
export function markPlayer(el: HTMLElement) {
  let want: Sign = 'rest'
  let now: Sign = 'rest'
  let running: Animation | null = null
  let gone = false
  const sheet = (of: 'working' | 'done') => el.querySelector<HTMLImageElement>(`img[data-sheet=${of}]`)!
  const ready = (of: 'working' | 'done') => {
    const img = sheet(of)
    if (!img.getAttribute('src')) img.src = img.dataset.src!
    return img.decode()
  }
  const rest = () => {
    running?.cancel()
    running = null
    now = 'rest'
    delete el.dataset.plays
  }
  const seen = () => {
    if (document.hidden) running?.pause()
    else if (running?.playState === 'paused') running.play()
  }
  const lap = SHEETS.working.seconds * 1000

  function start(of: 'working' | 'done') {
    const s = SHEETS[of]
    running?.cancel()
    now = of
    const a = sheet(of).animate(steps(s), { duration: s.seconds * 1000, iterations: of === 'working' ? Infinity : 1, fill: 'both' })
    running = a
    el.dataset.plays = of
    a.onfinish = () => {
      if (running !== a) return
      if (want === now && of === 'working') return start('working')
      if (of === 'done' && want === 'done') want = 'rest'
      rest()
      go()
    }
    seen()
  }
  function go() {
    if (gone) return
    if (lessMotion() || typeof el.animate !== 'function') return rest()
    if (now === 'working' && running) {
      if (want === 'working') {
        // Work again while the light runs home: it slows down and goes on.
        running.effect!.updateTiming({ iterations: Infinity })
        running.updatePlaybackRate(1)
      } else {
        const t = Number(running.currentTime ?? 0)
        const left = lap - (t % lap)
        running.effect!.updateTiming({ iterations: Math.floor(t / lap) + 1 })
        running.updatePlaybackRate(Math.max(1, left / (HOME * 1000)))
      }
      return
    }
    // The short sign is played to its end; then what is wanted.
    if (now === 'done') return
    if (want === 'rest') return rest()
    const of = want
    // The still picture stays until the sheet can be drawn. The next one is fetched meanwhile.
    ready(of).then(
      () => {
        if (!gone && want === of && now !== of) start(of)
        if (of === 'working') void ready('done').catch(() => undefined)
      },
      () => undefined,
    )
  }
  const motion = typeof window.matchMedia === 'function' ? window.matchMedia('(prefers-reduced-motion: reduce)') : null
  const asked = () => {
    rest()
    if (want === 'done') want = 'rest'
    go()
  }
  document.addEventListener('visibilitychange', seen)
  motion?.addEventListener?.('change', asked)
  return {
    show(sign: Sign) {
      want = sign
      go()
    },
    leave() {
      gone = true
      rest()
      document.removeEventListener('visibilitychange', seen)
      motion?.removeEventListener?.('change', asked)
    },
  }
}
