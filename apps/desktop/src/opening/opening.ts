// The opening, from the start of OVS until the studio stands there (spec: Open-VFX-Studio-dev specs/2026-12-23-opening.md):
// a clear window over the display in which film winds round the studio's place, turns over and is the studio. This is its
// course, without Electron (main.ts gives it the windows). It never holds the studio back for long: whatever goes wrong or
// comes late, the studio is shown. What it cannot do (no graphics card for it, too slow, less motion asked for) the logo does.

/** The studio's window as it stands ready, in its own pixels (BGRA, as Electron gives it). */
export type Picture = { width: number; height: number; bgra: Uint8Array }
/** What the opening's page says. `out`: its first picture is on the screen.
 *  `covered`: the studio's place shows its own picture. `gone`: nothing of the film is left. `skip`: a click on the
 *  studio's place, the user does not want to wait for it. */
export type Said = { kind: 'out' } | { kind: 'failed'; why: string } | { kind: 'covered' } | { kind: 'gone' } | { kind: 'skip' }

export type Stage = {
  /** The clear window: tell its page something; bring it above the studio; close it (more than once does no harm). */
  back(picture: Picture | null): void
  /** The studio stands beneath: its place becomes clear, and the studio's own motion may begin. */
  through(): void
  raise(): void
  close(): void
  /** The studio's window. */
  capture(): Promise<Picture | null>
  showStudio(): void
  raiseStudio(): void
  /** The logo, instead of the film: shows it; how long it still has to be seen; takes it away. */
  logo(): void
  logoHold(): number
  closeLogo(): void
  after(ms: number, then: () => void): void
}

/** The studio is ready and the film's first picture is not there yet: it gets this long, then there is no film. */
export const LATE = 120
/** The film from its first picture until the studio's window stands. */
export const FILM = 1200
/** From ready until the studio's place must be covered; the studio is shown then in any case. (The studio is ready 0.1 s
 *  after the film's first picture at the soonest.) */
export const COVER = FILM - 100
/** Windows' own way of opening a window takes this long; beneath the film nobody sees it. */
export const BENEATH = 240
const RAISED = 60
/** What the film still does round the open window ends within this. */
const TAIL = 1500
const GONE = 100

export type Opening = { said(s: Said): void; ready(): void; end(): void; readonly over: boolean }

/** `film` false: the logo from the start. `done`: the studio is shown and nothing of the opening is left. */
export function startOpening(s: Stage, film: boolean, done: () => void): Opening {
  let at: 'preparing' | 'out' | 'logo' | 'handing' | 'covered' | 'through' | 'over' = film ? 'preparing' : 'logo'
  let ready = false
  let shown = false
  let skipped = false
  if (!film) s.logo()

  const show = () => {
    if (shown) return
    shown = true
    s.showStudio()
  }
  const finish = () => {
    if (at === 'over') return
    at = 'over'
    show()
    s.closeLogo()
    s.close()
    done()
  }
  const leaveLogo = () => s.after(s.logoHold(), () => at === 'logo' && finish())

  const handOver = () => {
    at = 'handing'
    s.after(COVER, () => at === 'handing' && finish())
    s.capture()
      .catch(() => null)
      .then((picture) => {
        if (at === 'handing') s.back(picture)
      })
  }

  return {
    said(m) {
      if (at === 'over') return
      if (m.kind === 'out' && at === 'preparing') {
        at = 'out'
        if (ready) handOver()
      } else if (m.kind === 'failed') {
        // Before the film was seen the logo does it; afterwards the studio, as soon as it is there.
        if (ready) return finish()
        at = 'logo'
        s.logo()
        s.close()
      } else if (m.kind === 'covered' && at === 'handing') {
        at = 'covered'
        show()
        s.after(BENEATH, () => {
          if (at !== 'covered') return
          s.raiseStudio()
          s.raise()
          s.after(RAISED, () => {
            if (at !== 'covered') return
            at = 'through'
            s.through()
            s.after(TAIL, () => at === 'through' && finish())
          })
        })
      } else if (m.kind === 'gone' && at === 'through') s.after(GONE, finish)
      else if (m.kind === 'skip') {
        // Nothing to jump to before the studio is ready: then it comes at once.
        skipped = true
        if (ready && !shown) finish()
      }
    },
    ready() {
      if (ready || at === 'over') return
      ready = true
      if (skipped) finish()
      else if (at === 'logo') leaveLogo()
      else if (at === 'out') handOver()
      else s.after(LATE, () => at === 'preparing' && finish())
    },
    /** OVS closes, or has something to say: everything of the opening goes at once; the studio is not shown by it. */
    end() {
      if (at === 'over') return
      at = 'over'
      s.closeLogo()
      s.close()
    },
    get over() {
      return at === 'over'
    },
  }
}
