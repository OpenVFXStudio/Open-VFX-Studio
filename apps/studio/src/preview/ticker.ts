// What drives the playback clock: the screen's frames while the window shows. A window that is minimised or covered gets
// no animation frames, and its timers come once a second after a while, but sound goes on. So there the beat comes from a
// worker, whose timers are not slowed: playback still ends, loops and goes from clip to clip where it should.

/** Between two beats in a hidden window: as often as a 60 Hz screen. */
const BEAT_MS = 16

export const windowHidden = (): boolean => document.visibilityState === 'hidden'

/** A beat from a worker; from this page's own timers where there are no workers. Returns the way to end it. */
function beats(on: () => void): () => void {
  if (typeof Worker === 'undefined') {
    const t = setInterval(on, BEAT_MS)
    return () => clearInterval(t)
  }
  const url = URL.createObjectURL(new Blob([`setInterval(() => postMessage(0), ${BEAT_MS})`], { type: 'text/javascript' }))
  const worker = new Worker(url)
  worker.onmessage = on
  return () => {
    worker.terminate()
    URL.revokeObjectURL(url)
  }
}

/** Calls `on` with the time (as performance.now()) on every frame of the screen, or on every beat while the window is
 *  hidden, until what it returns is called. */
export function onEveryTick(on: (now: number) => void): () => void {
  let raf = 0
  let endBeats: (() => void) | null = null
  const frame = (now: number) => {
    // Asked for next first: `on` may end it all.
    raf = requestAnimationFrame(frame)
    on(now)
  }
  const start = () => {
    cancelAnimationFrame(raf)
    endBeats?.()
    endBeats = null
    if (windowHidden()) endBeats = beats(() => on(performance.now()))
    else raf = requestAnimationFrame(frame)
  }
  start()
  document.addEventListener('visibilitychange', start)
  return () => {
    document.removeEventListener('visibilitychange', start)
    cancelAnimationFrame(raf)
    endBeats?.()
    endBeats = null
  }
}
