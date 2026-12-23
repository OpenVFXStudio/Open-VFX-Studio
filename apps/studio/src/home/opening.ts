// Where the program's opening ends and the home screen begins: the first picture of this page as numbers, and the word
// that lets its own motion start. The program's opening (apps/desktop/src/opening) holds it before it is drawn: the last
// project's picture stands on the wall, without the name and the buttons, and is what the opening's film carries. begin(),
// once the window is seen: the letters and the buttons come. Nobody holds it: the page opens by itself, its film falling in. (Spec: 2026-12-23-opening.)
import { inBlocks, layout, reach } from './glyphs'
import { measureIn, nameFont, setName, TALL, type SetName } from './name'
import { loopOf, nameAt, placesIn, roundOf, type Room } from './place'

/** The wall's green, #0bcf7d, 0 to 1. */
export const GREEN: [number, number, number] = [11 / 255, 207 / 255, 125 / 255]

/** A name as it stands before the wall: its lines, the font, and its middle from the page's top. */
export function nameIn(room: Room, first: boolean, lang: string, name: string): SetName & { font: string; block: boolean; middle: number } {
  const block = inBlocks(name)
  const box = placesIn(room, first).name
  const font = nameFont(lang)
  const set = setName(name, box, box.large, block ? (t) => layout(t).width : measureIn(font), block ? 1 : TALL, block ? reach : undefined)
  return { ...set, font, block, middle: nameAt(room, first, set.height) }
}

/**
 * The page's first picture, before anything on it has moved: the green wall, the film hanging round the name, the letters.
 * All in px of the page from its middle (y up, z towards the eye); `name` is the last project's, or OPEN VFX STUDIO before the first one.
 */
export function firstPose(room: Room, first: boolean, lang: string, name: string) {
  const { one, loop } = placesIn(room, first)
  const letters = nameIn(room, first, lang, name)
  return {
    wall: { green: GREEN, z: -2.15 * one },
    film: { width: loop.W, at: loopOf(room, first, roundOf(room, first, letters.middle, letters.width)) },
    letters: { ...letters, y: room.height / 2 - letters.middle },
  }
}

/** The shell's opening (apps/desktop preload): only on a start which has one, only for the first page. */
type Shell = { project: boolean; stands(): void; onSeen(then: () => void): void }
const shell = () => (globalThis as { ovsDesktop?: { opening?: Shell | null } }).ovsDesktop?.opening ?? null

/** At the start of the page: with an opening it waits for that. */
export function awaitOpening(): void {
  const s = shell()
  if (!s) return
  hold()
  s.onSeen(begin)
}
let told = false
/** `home` or `editor` is drawn: tells the opening, once, when that picture is on the page. A home screen that a project is
 *  about to replace says nothing. */
export function stands(what: 'home' | 'editor'): void {
  const s = shell()
  if (!s || told || !holding || (what === 'home' && s.project)) return
  told = true
  nextPicture(() => nextPicture(() => s.stands()))
}

let holding = false
let waiting: (() => void) | null = null
/** The page stands still in its first picture until begin(). */
export function hold(): void {
  holding = true
}
export const held = (): boolean => holding
/** With the screen's next picture. While the opening holds the page its window is hidden, and Windows gives a hidden window few
 *  pictures or none: then after a moment all the same. Returns what calls it off. */
export function nextPicture(then: (now: number) => void): () => void {
  let timer = 0
  const once = (now: number) => {
    off()
    then(now)
  }
  const frame = requestAnimationFrame(once)
  const off = () => {
    cancelAnimationFrame(frame)
    window.clearTimeout(timer)
  }
  if (holding) timer = window.setTimeout(() => once(performance.now()), 20)
  return off
}
export function begin(): void {
  holding = false
  waiting?.()
  waiting = null
}
/** What begin() starts: one page at a time. */
export function onBegin(start: (() => void) | null): void {
  waiting = start
}
