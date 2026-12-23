// The mark that moves (the agent's orb): at rest the still picture; at work the light starts, goes round, and stops again;
// done: then the short sign. Each piece is a sheet of pictures (12 in a row) that slides behind a window one picture big. It
// slides by transform alone, so the page neither paints nor lays out for it, and only while it is seen.
import { lessMotion } from '../ui/motion'
import made from './frames.json'

export type Sign = 'rest' | 'working' | 'done'
/** Every piece begins with the picture the one before it ends with: rest, start, work (a lap, seamless), stop, rest; done from
 *  rest to rest. */
export const PIECES = ['start', 'work', 'stop', 'done'] as const
export type Piece = (typeof PIECES)[number]
export type Sheet = { frames: number; seconds: number }
export const COLUMNS = 12
/** As they are made with the mark, 30 pictures a second. */
export const SHEETS: Record<Piece, Sheet> = made
/** When the work ends in the middle of a lap, the light runs to the seam in at most this long: no jump. */
const HOME = 0.45

/** What follows when a piece has ended. */
export function after(piece: Piece | 'rest', want: Sign): Piece | 'rest' {
  if (piece === 'start' || piece === 'work') return want === 'working' ? 'work' : 'stop'
  if (want === 'working') return 'start'
  return want === 'done' && piece !== 'done' ? 'done' : 'rest'
}

/** Where the sheet stands for each picture: the last keyframe only closes the time of the last picture. */
export function steps({ frames }: Sheet): Keyframe[] {
  const rows = Math.ceil(frames / COLUMNS)
  const at = (i: number) => `translate(${(-(i % COLUMNS) * 100) / COLUMNS}%, ${(-Math.floor(i / COLUMNS) * 100) / rows}%)`
  return [...Array.from({ length: frames }, (_, i) => ({ transform: at(i), offset: i / frames, easing: 'steps(1)' })), { transform: at(frames - 1), offset: 1 }]
}

/** The sheet's size when one of its pictures fills the box. */
export const sheetSize = ({ frames }: Sheet) => ({ width: `${COLUMNS * 100}%`, height: `${Math.ceil(frames / COLUMNS) * 100}%` })

/** `el` holds an `img[data-sheet]` for every piece (its file in `data-src`: read when first needed). */
export function markPlayer(el: HTMLElement) {
  let want: Sign = 'rest'
  let now: Piece | 'rest' = 'rest'
  let running: Animation | null = null
  let gone = false
  const sheet = (of: Piece) => el.querySelector<HTMLImageElement>(`img[data-sheet=${of}]`)!
  const ready = (of: Piece) => {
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
  const lap = SHEETS.work.seconds * 1000

  function start(of: Piece) {
    const before = running
    now = of
    const a = sheet(of).animate(steps(SHEETS[of]), { duration: SHEETS[of].seconds * 1000, iterations: of === 'work' ? Infinity : 1, fill: 'both' })
    running = a
    el.dataset.plays = of
    before?.cancel()
    a.onfinish = () => running === a && next()
    seen()
  }
  /** The piece has ended, or nothing plays: the next one. Its sheet may still be read: the last picture stays meanwhile. */
  function next() {
    const of = after(now, want)
    if (of === 'rest') {
      if (want === 'done') want = 'rest'
      return rest()
    }
    const from = now
    ready(of).then(
      () => {
        if (gone || now !== from) return
        // What is wanted may have changed while it was read.
        if (after(from, want) === of) start(of)
        else next()
        if (from === 'rest') for (const p of PIECES) void ready(p).catch(() => undefined)
      },
      () => !gone && now === from && rest(),
    )
  }
  function go() {
    if (gone) return
    if (lessMotion() || typeof el.animate !== 'function') return rest()
    if (now === 'rest') return next()
    // The others are short and play to their end.
    if (now !== 'work' || !running) return
    if (want === 'working') {
      // Work again while the light runs to the seam: it slows down and goes on.
      running.effect!.updateTiming({ iterations: Infinity })
      running.updatePlaybackRate(1)
    } else {
      const t = Number(running.currentTime ?? 0)
      running.effect!.updateTiming({ iterations: Math.floor(t / lap) + 1 })
      running.updatePlaybackRate(Math.max(1, (lap - (t % lap)) / (HOME * 1000)))
    }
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
