// A page effect's settings under its card in the Effects list (stage 3; Task 15 of Open-VFX-Studio-dev
// plans/2026-12-18-effect-pages, "On a clip"): built from the page's header, in its order. A number is a KeyedRow (the
// slider from the header's min to max; ◇ keys it at the playhead's key time, as every clip key, in source frames), a
// colour the colour well, a toggle a switch, a choice a select. A setting the clip leaves out shows the header's
// default. The labels are the header's (`ko.labels` in Korean), else the setting's name. Each change goes to `onChange`
// as the setting's whole new value: the list sends it as one setItem.
import { isKeyed, type Keyed } from '@ovs/project/keys'
import type { PageEffect, SettingValue } from '@ovs/project'
import type { SettingSpec } from '@ovs/scene/effect-protocol'
import { ColourField } from './ColourField'
import { KeyedRow } from './KeyedRow'

export type PageEffectSettingsProps = {
  fx: PageEffect
  /** The header's settings, in order. */
  specs: readonly SettingSpec[]
  /** The header's Korean labels, when the studio is in Korean. */
  labels?: Record<string, string>
  /** The clip's key time at the playhead, the key times it shows (inclusive, lowest first), and whether the playhead
   *  is on it (decided in timeline frames). */
  keyFrame: number
  range: { from: number; to: number }
  onItem: boolean
  /** The playhead, the timeline frame of a key time (null: never shown) and the key time at the playhead now. */
  playhead: number
  timelineOf: (f: number) => number | null
  keyFrameNow: () => number
  /** Changes when the handlers act differently (the clip and its version). */
  edits: string
  held: boolean
  onJump(f: number): void
  onChange(name: string, value: SettingValue): void
}

const COLOUR = /^#[0-9a-f]{6}$/i

/** A slider step for a range a header gives no step for: a round power of ten, about a hundredth of it. */
export function autoStep(min: number, max: number): number {
  const span = Math.abs(max - min)
  if (!(span > 0) || !Number.isFinite(span)) return 1
  return 10 ** Math.floor(Math.log10(span / 100))
}

export function PageEffectSettings(p: PageEffectSettingsProps) {
  const label = (s: SettingSpec) => p.labels?.[s.name] || s.label || s.name
  const stored = (name: string): SettingValue | undefined => (Object.prototype.hasOwnProperty.call(p.fx.settings, name) ? p.fx.settings[name] : undefined)
  return (
    <>
      {p.specs.map((s) => {
        const id = `${p.fx.id}-${s.name}`
        const v = stored(s.name)
        const text = label(s)
        switch (s.kind) {
          case 'number': {
            const keyed: Keyed = typeof v === 'number' || (typeof v === 'object' && v !== null && isKeyed(v)) ? v : s.default
            return (
              <KeyedRow
                key={id}
                id={id}
                label={text}
                keyed={keyed}
                keyFrame={p.keyFrame}
                range={p.range}
                onItem={p.onItem}
                min={s.min}
                max={s.max}
                step={s.step ?? autoStep(s.min, s.max)}
                held={p.held}
                onChange={(next) => p.onChange(s.name, next)}
                onJump={p.onJump}
                timelineOf={p.timelineOf}
                playhead={p.playhead}
                edits={p.edits}
                keyFrameNow={p.keyFrameNow}
              />
            )
          }
          case 'color':
            return (
              <div key={id} className="prop-row">
                <span className="prop-label" title={text}>{text}</span>
                <ColourField label={text} value={typeof v === 'string' && COLOUR.test(v) ? v.toLowerCase() : s.default.toLowerCase()} disabled={p.held} onCommit={(c) => p.onChange(s.name, c)} />
              </div>
            )
          case 'toggle': {
            const on = typeof v === 'boolean' ? v : s.default
            return (
              <div key={id} className="prop-row">
                <span className="prop-label" title={text}>{text}</span>
                <span className="prop-switch">
                  <input type="checkbox" role="switch" aria-label={text} checked={on} disabled={p.held} onChange={() => p.onChange(s.name, !on)} />
                </span>
              </div>
            )
          }
          case 'choice': {
            const chosen = typeof v === 'string' && s.options.includes(v) ? v : s.default
            return (
              <div key={id} className="prop-row">
                <span className="prop-label" title={text}>{text}</span>
                <select className="prop-select" aria-label={text} value={chosen} disabled={p.held} onChange={(e) => p.onChange(s.name, e.target.value)}>
                  {s.options.map((o) => (
                    <option key={o} value={o}>
                      {o}
                    </option>
                  ))}
                </select>
              </div>
            )
          }
        }
      })}
    </>
  )
}
