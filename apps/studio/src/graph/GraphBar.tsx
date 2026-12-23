// The bar over the keyframe graph: the steps between keys, the named curves, and what the value in use and its speed are.
import { useRef, useState } from 'react'
import { CURVES, itemEnd, valueAt, type Curve } from '@ovs/project'
import { useT } from '../i18n'
import { typedNumber } from '../i18n/format'
import { useStudio } from '../store'
import { addKey, curveShown, deleteKeys, keysOf, type Picked, type Planned } from './plan'
import type { KeyedItem, Line } from './values'

/** Small pictures of the named curves (18 px). */
const CURVE_ICON: Record<Curve, string> = {
  linear: 'M3 15L15 3',
  hold: 'M3 15h12V3',
  in: 'M3 15c7 0 10-3 12-12',
  out: 'M3 15C5 6 8 3 15 3',
  inOut: 'M3 15c8 0 4-12 12-12',
  smooth: 'M3 15c5 0 7-12 12-12',
  snappy: 'M3 15C4 5 5 3 15 3',
  overshoot: 'M3 15C6 6 7 1 10 2.5 12 3.5 13 5 15 5',
}

export const Icon = ({ d }: { d: string }) => (
  <svg viewBox="0 0 24 24" aria-hidden="true">
    <path d={d} />
  </svg>
)

/** A shown number: as many decimals as its step needs, none that say nothing. */
export const written = (v: number, step: number): string => {
  const s = v.toFixed(step >= 0.1 ? 1 : 2)
  return Number(s) === 0 ? '0' : s.replace(/\.?0+$/, '')
}

/** How fast a value changes at timeline frame `t`, in shown units a second. */
export const pace = (l: Line, t: number, fps: number): number => {
  const v = (f: number) => valueAt(l.keyed, l.key(f)) * l.factor
  // Key times of a clip at another speed are whole; else a hair on, so a corner shows the way it goes on.
  const d = Number.isInteger(l.key(t + 0.25)) ? 1 : 0.01
  return ((v(t + d) - v(t)) / d) * fps
}

/** ‹ ◆ ›: the key before, one at the playhead for every value that shows (or it gone), the key after. */
export function Steps({ lines, item, held, step, edit }: { lines: readonly Line[]; item: KeyedItem; held: boolean; step(dir: -1 | 1): void; edit(p: Planned): void }) {
  const m = useT()
  const onItem = useStudio((s) => s.playhead >= item.start && s.playhead < itemEnd(item))
  const at = (t: number): Record<string, number[]> => Object.fromEntries(lines.flatMap((l) => (keysOf(l).some((k) => k.f === l.key(t)) ? [[l.id, [l.key(t)]]] : [])))
  const here = useStudio((s) => Object.keys(at(s.playhead)).length > 0)
  const toggle = () => {
    const t = useStudio.getState().playhead
    if (here) return edit(deleteKeys(lines, at(t)))
    const added = lines.map((l) => addKey(l, t))
    edit({ changes: new Map(added.flatMap((p) => [...p.changes])), picked: Object.assign({}, ...added.map((p) => p.picked)) as Picked })
  }
  const name = here ? m.graph.removeHere : m.graph.addHere
  return (
    <div className="gr-steps">
      <button type="button" className="tl-tool" aria-label={m.graph.previous} title={m.graph.previous} disabled={!lines.length} onClick={() => step(-1)}>
        <Icon d="M14 6l-6 6 6 6" />
      </button>
      <button type="button" className={here ? 'tl-tool gr-here on' : 'tl-tool gr-here'} aria-label={name} title={name} disabled={held || !lines.length || !onItem} onClick={toggle}>
        <Icon d="M12 5l7 7-7 7-7-7z" />
      </button>
      <button type="button" className="tl-tool" aria-label={m.graph.next} title={m.graph.next} disabled={!lines.length} onClick={() => step(1)}>
        <Icon d="M10 6l6 6-6 6" />
      </button>
    </div>
  )
}

export function CurveButtons({ lines, picked, held, choose }: { lines: readonly Line[]; picked: Picked; held: boolean; choose(c: Curve): void }) {
  const m = useT()
  const now = useStudio((s) => curveShown(lines, picked, (l) => l.key(s.playhead)))
  return (
    <div className="gr-curves" role="group" aria-label={m.graph.curves}>
      {CURVES.map((c) => (
        <button key={c} type="button" className="tl-tool" data-curve={c} aria-label={m.graph.curve[c]} title={m.graph.curve[c]} aria-pressed={now === c} disabled={held || now === null} onClick={() => choose(c)}>
          <svg viewBox="0 0 18 18" aria-hidden="true">
            <path d={CURVE_ICON[c]} />
          </svg>
        </button>
      ))}
    </div>
  )
}

/** The value in use at its picked keys, or at the playhead, to read and to type; and how fast it changes there. */
export function Readings({ line, picks, fps, held, within, put }: { line: Line; picks: readonly number[] | undefined; fps: number; held: boolean; within(t: number): boolean; /** `t`: a key at that timeline frame; null: the picked keys. */ put(v: number, t: number | null): void }) {
  const m = useT()
  const playhead = useStudio((s) => s.playhead)
  const values = picks?.length ? [...new Set(keysOf(line).flatMap((k) => (picks.includes(k.f) ? [k.v] : [])))] : null
  const t = picks?.length ? (line.at(picks[0]!) ?? playhead) : playhead
  const here = values ? values[0] : valueAt(line.keyed, line.key(playhead))
  const now = here === undefined || (values && values.length > 1) ? '' : written(here * line.factor, line.step)
  // What is typed is read from the ref when it is left: the last keystroke may not have been drawn yet.
  const typed = useRef<string | null>(null)
  const [text, setText] = useState<string | null>(null)
  const set = (v: string | null) => {
    typed.current = v
    setText(v)
  }
  const commit = () => {
    const v = typedNumber(typed.current ?? '')
    if (typed.current !== now && Number.isFinite(v)) put(v / line.factor, values ? null : playhead)
    set(null)
  }
  const unit = line.unit === 'none' ? '' : m.properties.unit[line.unit]
  return (
    <div className="gr-reads">
      <label className="gr-value">
        <span>{m.graph.value}</span>
        <input
          type="text"
          inputMode="decimal"
          data-testid="graph-value"
          value={text ?? now}
          disabled={held || (!values && !within(playhead))}
          onFocus={(e) => e.currentTarget.select()}
          onChange={(e) => set(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => {
            if (e.key === 'Enter') commit()
            else if (e.key === 'Escape' && text !== null) set(null)
            else return
            e.preventDefault()
            e.stopPropagation()
          }}
        />
        <em>{unit}</em>
      </label>
      <span className="gr-speed">
        <span>{m.graph.speed}</span>
        <output data-testid="graph-speed">{`${written(pace(line, t, fps), line.step)}${unit}${m.effects.unit.perSecond}`}</output>
      </span>
    </div>
  )
}
