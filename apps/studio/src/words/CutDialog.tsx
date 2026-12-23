// "Cut it from the video": before a spoken line is cut out of the picture and the sound, what goes is shown, track by
// track, and any track can be left as it is (music that should run on). Nothing happens until Cut is pressed.
import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { cutParts, cutRanges, cutTracks, mergeRanges, type CutPart, type Plan, type Range, type Sequence } from '@ovs/project'
import { api } from '../api'
import { plainError } from '../errors'
import { useT } from '../i18n'
import { agentBusy, useStudio } from '../store'
import { applyPlan, note } from '../timeline/act'
import { trackCalled } from '../timeline/rows'
import { Backdrop } from '../ui/Backdrop'
import { sequenceNow } from './edit'
import { lineTime, type Line } from './lines'

/** Every caption track is one row of the list: a long video has dozens. */
const CAPTIONS = 'captions'
type Row = { id: string; tracks: string[]; name: string; whole: number; part: number; state: CutPart['state'] }

/** The tracks the cut goes through unless told otherwise: those that follow cuts, and those of the lines themselves. */
export const firstTracks = (seq: Sequence, lines: readonly Line[]): string[] => {
  const own = new Set(lines.map((l) => l.track.id))
  return [...new Set([...cutTracks(seq).map((t) => t.id), ...seq.tracks.filter((t) => own.has(t.id) && !t.locked).map((t) => t.id)])]
}

export function CutDialog({ lines, onClose }: { lines: readonly Line[]; onClose(): void }) {
  const m = useT()
  const w = m.words
  const seq = useStudio((s) => (s.currentSequence ? s.sequences.get(s.currentSequence) : undefined))
  const fps = useStudio((s) => s.project?.fps ?? 30)
  const held = useStudio(agentBusy)
  const [through, setThrough] = useState<ReadonlySet<string>>(() => new Set(seq ? firstTracks(seq, lines) : []))
  const cancel = useRef<HTMLButtonElement>(null)
  useEffect(() => {
    const back = document.activeElement as HTMLElement | null
    cancel.current?.focus()
    return () => back?.focus?.()
  }, [])
  if (!seq) return null
  const ranges: Range[] = mergeRanges(lines)
  const seconds = (of: readonly Range[]) => w.cut.seconds(Math.round((of.reduce((n, r) => n + r.end - r.start, 0) / fps) * 100) / 100)
  const length = seconds(ranges)
  const rows: Row[] = []
  for (const p of cutParts(seq, ranges, [...through])) {
    const i = seq.tracks.findIndex((t) => t.id === p.track)
    const caption = seq.tracks[i]!.kind === 'caption'
    const row = caption && p.state !== 'locked' ? rows.find((r) => r.id === CAPTIONS) : undefined
    if (row) {
      row.tracks.push(p.track)
      row.whole += p.whole
      row.part += p.part
      if (p.state === 'cut') row.state = 'cut'
    } else rows.push({ id: caption && p.state !== 'locked' ? CAPTIONS : p.track, tracks: [p.track], name: caption && p.state !== 'locked' ? w.captions : trackCalled(seq.tracks, i), whole: p.whole, part: p.part, state: p.state })
  }
  // The captions under the pictures and the sound, as one row.
  rows.sort((a, b) => Number(a.id === CAPTIONS) - Number(b.id === CAPTIONS))
  const toggle = (r: Row, on: boolean) => {
    // One row stands for all the caption tracks: those with nothing here must go along too, or their lines drift.
    const ids = r.id === CAPTIONS ? seq.tracks.filter((t) => t.kind === 'caption').map((t) => t.id) : r.tracks
    const next = new Set(through)
    for (const id of ids) on ? next.add(id) : next.delete(id)
    setThrough(next)
  }
  const cut = async () => {
    const asked = sequenceNow()?.id
    if (!asked || agentBusy(useStudio.getState())) return
    onClose()
    const tracks = [...through]
    // Each edge where it is quietest beside the words. Without an answer the lines' own times do.
    const heard = await api.post<{ ranges: Range[] }>('/api/audio/cut-edges', { sequence: asked, ranges, tracks }).catch(() => null)
    const s = useStudio.getState()
    const now = sequenceNow()
    if (now?.id !== asked || !s.project || agentBusy(s)) return
    const at = heard?.ranges.length ? heard.ranges : ranges
    let plan: Plan
    try {
      plan = cutRanges({ project: s.project, sequences: s.sequences }, now.id, at, { tracks, soft: true })
    } catch (e) {
      return note(plainError(e, m))
    }
    if (applyPlan(now, plan, 'gap', 'cutWords')) {
      s.setSelection([])
      s.setPlayhead(at[0]!.start)
      if (!plan.stopped) note(w.cut.done(seconds(at)))
    }
  }
  return createPortal(
    <Backdrop onClose={onClose}>
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby="words-cut-title"
        className="dialog words-cut"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key !== 'Escape') return
          e.stopPropagation()
          onClose()
        }}
      >
        <h2 id="words-cut-title">{w.cut.title}</h2>
        <div className="dialog-body scroll-area">
          <ul className="words-cut-lines">
            {lines.slice(0, 4).map((l) => (
              <li key={l.id}>
                <span className="words-when">{lineTime(l.start, fps)}</span>
                <span>{l.text || w.text}</span>
              </li>
            ))}
            {lines.length > 4 && <li className="more">{w.cut.more(lines.length - 4)}</li>}
          </ul>
          <p className="hint">{w.cut.what(length)}</p>
          <fieldset className="words-cut-tracks">
            <legend>{w.cut.tracks}</legend>
            {rows.map((r) => (
              <label key={r.id} className={r.state === 'locked' ? 'off' : undefined}>
                <input type="checkbox" checked={r.state === 'cut'} disabled={r.state === 'locked'} onChange={(e) => toggle(r, e.target.checked)} />
                <span className="name">{r.name}</span>
                <span className="what">{r.state === 'locked' ? w.cut.locked : r.state === 'stays' ? w.cut.stays : w.cut.goes(r.whole, r.part, r.id === CAPTIONS)}</span>
              </label>
            ))}
          </fieldset>
        </div>
        <div className="confirm-actions">
          <button ref={cancel} type="button" onClick={onClose}>
            {m.conversations.cancel}
          </button>
          <button type="button" className="primary" disabled={held || !rows.some((r) => r.state === 'cut')} onClick={() => void cut()}>
            {w.cut.go}
          </button>
        </div>
      </div>
    </Backdrop>,
    document.body,
  )
}
