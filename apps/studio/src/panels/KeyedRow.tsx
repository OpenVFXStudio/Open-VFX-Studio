// One keyframable value in the Properties section: label, slider, number field, the key diamond and ‹ › to the previous /
// next key (stage 1 of Open-VFX-Studio-dev specs/2026-12-17-effects-keyframes-speed-design.md). The row shows the
// value at the playhead; a change there is one undoable edit: a plain number stays plain, a keyed one gets or moves its
// key at the playhead. Frames here are the item's own key time (itemKeyFrame; the Speed row's speed frames), never
// timeline frames; `timelineOf` places them on the timeline for the arrows.
import { memo, useId, useRef, useState } from 'react'
import { isKeyed, keyFrames, valueAt, type Keyed } from '@ovs/project/keys'
import { useT } from '../i18n'
import { typedNumber } from '../i18n/format'
import { editKeyed, toggleKey } from '../keyed'
import { useDropWhenHeld } from '../ui/half'
import type { Change, How } from '../workspace/together'

export { editKeyed, toggleKey }

export type KeyedRowProps = {
  /** The stem of the row's test ids (`prop-<id>-field` …). */
  id: string
  label: string
  /** The value as stored. */
  keyed: Keyed
  /** The value while the picture is being dragged, in place of the stored one. */
  live?: number
  /** The item's key time at the playhead. */
  keyFrame: number
  /** The key times the item shows on the timeline (inclusive, lowest first): the keys the arrows step to. */
  range: { from: number; to: number }
  /** The timeline frame of key time `f` (null: the item never shows it). With `playhead`, ‹ › go to the nearest key
   *  before / after the playhead in timeline order (a reversed clip's run against its key times; keys that land on the
   *  playhead's own frame are skipped, so a jump always moves). Without them, by key time. */
  timelineOf?: (f: number) => number | null
  /** The playhead's frame on the timeline (with `timelineOf`). */
  playhead?: number
  /** The playhead is on the item, decided in timeline frames: with speed, frames just off a slowed clip round to its
   *  end key times, so `keyFrame` inside `range` does not say it. */
  onItem: boolean
  unit?: string
  /** Shown = stored × factor (100 for a stored 0..1 shown in %). */
  factor?: number
  /** The slider's ends, shown units. A typed value is held to `lo`..`hi` (default: the slider's ends). */
  min: number
  max: number
  lo?: number
  hi?: number
  step: number
  /** Edits wait (an agent is working). */
  held: boolean
  /** false: a plain setting that never takes keys (an effect's settings): no diamond or arrows, their room kept. */
  keys?: boolean
  /** Others chosen have another value (together.ts): the field shows a dash, a drag says by how much. */
  mixed?: boolean
  onChange(next: Keyed, change: Change): void
  /** Moves the playhead to a key time. */
  onJump(f: number): void
  /** Changes whenever the handlers would act differently (the item and its version): with it, new handlers alone do
   *  not re-render the row, so the caller's handlers must act on the latest state. Without it, every new handler does. */
  edits?: string
  /** The item's key time at the playhead now. With it a plain row sits out playback frames (its value does not move)
   *  and its diamond reads the playhead when clicked. */
  keyFrameNow?: () => number
}

const sameRange = (a: KeyedRowProps['range'], b: KeyedRowProps['range']) => a.from === b.from && a.to === b.to

/** Whether a row would draw and act the same with `b` as with `a` (React.memo's check). A keyed row follows the
 *  playhead every frame; a plain one with `keyFrameNow` only when it goes on or off the item (its diamond). */
export function keyedRowPropsEqual(a: KeyedRowProps, b: KeyedRowProps): boolean {
  const keys = new Set([...Object.keys(a), ...Object.keys(b)] as (keyof KeyedRowProps)[])
  const token = a.edits !== undefined && b.edits !== undefined
  for (const k of keys) {
    if (k === 'keyFrame' || k === 'playhead') continue
    if (k === 'range') {
      if (!sameRange(a.range, b.range)) return false
      continue
    }
    if (token && typeof b[k] === 'function') continue
    if (a[k] !== b[k]) return false
  }
  // A plain row with keyFrameNow re-renders only when `onItem` changes (compared above).
  return isKeyed(b.keyed) || !b.keyFrameNow ? a.keyFrame === b.keyFrame && a.playhead === b.playhead : true
}

/** The keys ‹ and › go to: by timeline frame when the row has `timelineOf` and `playhead` (a key at the playhead's
 *  frame, or one never shown, is neither), else by key time. `frames` are sorted by key time. */
function neighbours(frames: number[], p: KeyedRowProps): { previous: number | undefined; next: number | undefined } {
  const { timelineOf, playhead } = p
  if (!timelineOf || playhead === undefined) return { previous: frames.filter((f) => f < p.keyFrame).at(-1), next: frames.find((f) => f > p.keyFrame) }
  let previous: { f: number; t: number } | undefined
  let next: { f: number; t: number } | undefined
  for (const f of frames) {
    const t = timelineOf(f)
    if (t === null) continue
    if (t < playhead && (previous === undefined || t > previous.t)) previous = { f, t }
    if (t > playhead && (next === undefined || t < next.t)) next = { f, t }
  }
  return { previous: previous?.f, next: next?.f }
}

const decimals = (step: number) => (step >= 1 ? 0 : step >= 0.1 ? 1 : 2)
const format = (v: number, step: number) => {
  const s = v.toFixed(decimals(step))
  return Number(s) === 0 ? (0).toFixed(decimals(step)) : s // never "-0"
}

/** One row; re-rendered only when what it shows or does changes (see `keyedRowPropsEqual`), so the Properties
 *  section's plain rows sit out playback. */
export const KeyedRow = memo(KeyedRowView, keyedRowPropsEqual)

function KeyedRowView(p: KeyedRowProps) {
  const m = useT()
  const hintId = useId()
  const factor = p.factor ?? 1
  const keyed = isKeyed(p.keyed)
  const within = (f: number) => f >= p.range.from && f <= p.range.to

  // The key time an edit lands on: the playhead's when the edit began (the first keystroke or slider move), so a value
  // typed during playback goes where editing started and is not lost when the playhead runs off the item.
  const [editAt, setEditAtState] = useState<number | null>(null)
  const editAtRef = useRef<number | null>(null)
  const setEditAt = (f: number | null) => {
    editAtRef.current = f
    setEditAtState(f)
  }
  const begin = () => {
    if (editAtRef.current === null) setEditAt(p.keyFrameNow?.() ?? p.keyFrame)
  }
  const at = editAt ?? p.keyFrame
  // An edit begun on the item keeps its key time; otherwise the playhead decides.
  const onItem = editAt !== null ? within(editAt) : p.onItem
  const shown = (p.live ?? valueAt(p.keyed, at)) * factor
  const frames = keyFrames(p.keyed).filter(within)
  const keyHere = keyed && keyFrames(p.keyed).includes(p.keyFrame)
  const { previous, next } = neighbours(frames, p)
  // A keyed value can only change at a frame of the item (there is no key time to put it at otherwise).
  const locked = p.held || (keyed && !onItem)

  // The slider's position while it is dragged, and the number field's text while it is typed in (null: not editing).
  // Refs too, so the release and leave handlers read what was last typed or dragged, never an older render's.
  const [draft, setDraftState] = useState<number | null>(null)
  const draftRef = useRef<number | null>(null)
  const setDraft = (d: number | null) => {
    draftRef.current = d
    setDraftState(d)
  }
  const [text, setTextState] = useState<string | null>(null)
  const textRef = useRef<string | null>(null)
  const setText = (t: string | null) => {
    textRef.current = t
    setTextState(t)
  }

  // An agent starting (or anything else locking the row) drops the half-made change.
  useDropWhenHeld(
    locked,
    () => draftRef.current !== null || textRef.current !== null,
    () => {
      setDraft(null)
      setText(null)
      setEditAt(null)
    },
  )

  const commit = (shownNext: number, how: How) => {
    const began = editAtRef.current
    const f = began ?? p.keyFrame
    setEditAt(null)
    if (!Number.isFinite(shownNext) || p.held || (keyed && !(began !== null ? within(began) : p.onItem))) return
    const lo = p.lo ?? p.min
    const hi = p.hi ?? p.max
    const v = Math.min(hi, Math.max(lo, shownNext)) / factor
    // The same again is a change where the others differ.
    if (!(p.mixed && how === 'set') && v === valueAt(p.keyed, f) && (!keyed || keyFrames(p.keyed).includes(f))) return
    p.onChange(editKeyed(p.keyed, f, v), { f, how })
  }
  // Only a slider that was moved commits: a value past the slider's ends (X typed as 2500) is not pulled in by a click
  // or a Tab onto it.
  const commitDraft = () => {
    const d = draftRef.current
    setDraft(null)
    if (d !== null) commit(d, 'by')
    else setEditAt(null)
  }
  const commitText = () => {
    const t = textRef.current
    setText(null)
    if (t !== null && t.trim() !== '') commit(typedNumber(t), 'set')
    else setEditAt(null)
  }

  const offItem = keyed && !onItem && !p.held
  const field = !p.mixed ? format(draft ?? shown, p.step) : draft === null ? '' : `${draft > shown ? '+' : ''}${format(draft - shown, p.step)}`
  const described = offItem ? { 'aria-describedby': hintId } : {}
  return (
    <div className="prop-row" role="group" aria-label={p.label}>
      <span className="prop-label" title={p.label}>{p.label}</span>
      <input
        type="range"
        data-testid={`prop-${p.id}-slider`}
        aria-label={p.label}
        min={p.min}
        max={p.max}
        step={p.step}
        value={Math.min(p.max, Math.max(p.min, draft ?? shown))}
        disabled={locked}
        {...described}
        onPointerDown={begin}
        onChange={(e) => {
          begin()
          setDraft(Number(e.target.value))
        }}
        onPointerUp={commitDraft}
        onKeyUp={commitDraft}
      />
      <span className="prop-number">
        <input
          type="text"
          inputMode="decimal"
          data-testid={`prop-${p.id}-field`}
          aria-label={p.label}
          value={text ?? field}
          placeholder={p.mixed ? '–' : undefined}
          disabled={locked}
          {...described}
          onChange={(e) => {
            begin()
            setText(e.target.value)
          }}
          onKeyDown={(e) => {
            if (e.key === 'Enter') commitText()
            else if (e.key === 'Escape' && text !== null) {
              // Back to the value; leaving the field afterwards keeps nothing.
              setText(null)
              setEditAt(null)
              e.stopPropagation()
            }
          }}
          onBlur={commitText}
        />
        {/* Always there, empty without a unit, so every row's field ends at the same place. */}
        <span className="prop-unit">{p.unit ?? ''}</span>
      </span>
      {p.keys === false ? (
        <span className="prop-keys prop-keys-none" aria-hidden="true" />
      ) : (
        <span className="prop-keys">
          <button
            type="button"
            className="key-step"
            data-testid={`prop-${p.id}-prev`}
            aria-label={m.properties.previousKey(p.label)}
            title={m.properties.previousKey(p.label)}
            disabled={previous === undefined}
            onClick={() => previous !== undefined && p.onJump(previous)}
          >
            ‹
          </button>
          <button
            type="button"
            className="key-diamond"
            data-testid={`prop-${p.id}-key`}
            aria-pressed={keyHere}
            aria-label={keyHere ? m.properties.removeKey(p.label) : m.properties.addKey(p.label)}
            title={keyHere ? m.properties.removeKey(p.label) : m.properties.addKey(p.label)}
            disabled={p.held || !p.onItem}
            onClick={() => {
              const f = p.keyFrameNow?.() ?? p.keyFrame
              p.onChange(toggleKey(p.keyed, f), { f, how: 'key' })
            }}
          >
            <svg viewBox="0 0 12 12" aria-hidden="true">
              <path d="M6 1.5L10.5 6 6 10.5 1.5 6z" />
            </svg>
          </button>
          <button
            type="button"
            className="key-step"
            data-testid={`prop-${p.id}-next`}
            aria-label={m.properties.nextKey(p.label)}
            title={m.properties.nextKey(p.label)}
            disabled={next === undefined}
            onClick={() => next !== undefined && p.onJump(next)}
          >
            ›
          </button>
        </span>
      )}
      {/* For screen readers only: a line under the row would make rows grow and shrink while the playhead runs on and
          off the item. The section's header says it once (PropertiesCard). */}
      {offItem && (
        <span id={hintId} className="sr-only">
          {m.properties.keysOffClip}
        </span>
      )}
    </div>
  )
}
