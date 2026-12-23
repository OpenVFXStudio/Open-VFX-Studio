// Where captions shown at the same time stand in the preview: the rule is the package's (caption-stack.ts, the render's
// twin), the sizes are measured by the drawing the two share, unscaled and out of sight.
import { captionLayers, mayStack, plainBox, stackLine, stackShifts, type CaptionLook, type Project, type Sequence, type StackBox } from '@ovs/project'
import { resolveTimeline, type Layer } from '@ovs/project/resolve'
import { captionBox, drawCaption } from '@ovs/scene/caption'
import { drawPlain, plainLook } from '@ovs/scene/caption-plain'

type Frame = { width: number; height: number }

const measured = new Map<string, StackBox | null>()
let host: HTMLElement | null = null

/** Where a caption's letters are in the frame when it stands alone; null where nothing is laid out (tests). */
function boxOf(text: string, look: CaptionLook | undefined, frame: Frame): StackBox | null {
  const key = `${frame.width}x${frame.height}${JSON.stringify(look)}\n${text}`
  const had = measured.get(key)
  if (had !== undefined) return had
  if (!host) {
    host = document.createElement('div')
    host.setAttribute('aria-hidden', 'true')
    host.append(document.createElement('div'))
  }
  if (!host.isConnected) document.body.append(host)
  host.style.cssText = `position: fixed; left: 0; top: 0; width: ${frame.width}px; height: ${frame.height}px; overflow: hidden; visibility: hidden; pointer-events: none; z-index: -1`
  const band = host.firstElementChild as HTMLElement
  if (look) drawCaption(band, text, look, frame)
  const box = look ? captionBox(band, look, frame) : drawPlain(band, text, frame) ? captionBox(band, plainLook(frame), frame) : plainBox(text, frame)
  band.replaceChildren()
  if (measured.size > 4000) measured.clear()
  measured.set(key, box)
  return box
}

let memo: { project: Project; sequences: Map<string, Sequence>; seq: string; shift: (l: Layer) => number } | null = null
const NONE = () => 0

/** How far a caption's layer is moved down (up below 0), in project pixels, to stand clear of the others. */
export function captionShift(project: Project, sequences: Map<string, Sequence>, seq: string, l: Layer): number {
  if (!memo || memo.project !== project || memo.sequences !== sequences || memo.seq !== seq) memo = { project, sequences, seq, shift: shifts(project, sequences, seq) }
  return memo.shift(l)
}

function shifts(project: Project, sequences: Map<string, Sequence>, seq: string): (l: Layer) => number {
  if (!mayStack(sequences.values())) return NONE
  let all: Layer[]
  try {
    all = captionLayers(resolveTimeline(project, sequences, seq, { start: 0, end: Number.MAX_SAFE_INTEGER }))
  } catch {
    return NONE // something elsewhere in the timeline is missing: what is here still shows
  }
  const said = (l: Layer) => l.source as { text: string; look?: CaptionLook }
  const at = stackShifts(all.map((l) => stackLine(l, said(l).look, project)), (i) => boxOf(said(all[i]!).text, said(all[i]!).look, project), project.height)
  const by = new Map<string, number[]>()
  all.forEach((l, i) => by.set(l.itemId, [...(by.get(l.itemId) ?? []), i]))
  return (l) => {
    const i = by.get(l.itemId)?.find((n) => all[n]!.start <= l.start && l.start < all[n]!.end)
    return i === undefined ? 0 : at(i)
  }
}
