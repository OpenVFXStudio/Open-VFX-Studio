// The inspector's part for transitions and fades: the chosen transition (its kind, length, place, sound and the kind's own
// settings), and a clip's two fades. Both take no props and read the store. A change goes to every chosen transition;
// the kind's settings only to those of that kind.
import { TRANSITION_KINDS, itemEnd, type Item } from '@ovs/project'
import { canCut, isCutKind, type CutItem, type CutSetting } from '@ovs/project/cuts'
import type { SettingSpec } from '@ovs/scene/effect-protocol'
import { effectWords } from '../cardWords'
import { useT } from '../i18n'
import { assetName } from '../media'
import { agentBusy, useStudio, type StudioState } from '../store'
import { sequenceShown } from '../timeline/act'
import { changeCut, chosenCuts, edgesOn, heldOf, putCut, jointsOf, removeCut, setFade, settingsOf } from '../timeline/cuts'
import { cutCardSettings, useCutPages } from '../timeline/cutPages'
import { itemLabel } from '../timeline/draw'
import { ColourField } from './ColourField'
import { KeyedRow } from './KeyedRow'
import { autoStep } from './PageEffectSettings'
import '../styles/cuts.css'

/** The clip or scene the inspector shows (after the merge: `useInspected()`). */
const shownItem = (s: StudioState): { item: CutItem; id: string } | null => {
  const seq = sequenceShown(s)
  for (const track of seq?.tracks ?? []) {
    const item = track.items.find((i) => i.id === s.selection[0])
    if (item) return canCut(track, item) && !track.locked ? { item, id: item.id } : null
  }
  return null
}

/** A transition is chosen: the inspector is its. */
export const cutChosen = (s: StudioState): boolean => s.cuts.length > 0 && chosenCuts(s).length > 0
/** The clip shown can fade. */
export const canFade = (s: StudioState): boolean => shownItem(s) !== null

const NO_KEYS = { keys: false as const, keyFrame: 0, range: { from: 0, to: 0 }, onItem: true, onJump: () => undefined }
/** Seconds as they are read: two places, none that say nothing. */
const secs = (frames: number, fps: number): string => String(Math.round((frames / fps) * 100) / 100)

export function CutInspector() {
  const m = useT()
  const s = useStudio()
  const { pages, page, title } = useCutPages()
  const cuts = chosenCuts(s)
  const held = agentBusy(s) || cuts.every((c) => c.track.locked)
  const cut = cuts[0]
  if (!cut || !s.project) return null
  const { fps, assets } = s.project
  const { transition: tr } = cut
  const sound = cuts.every((c) => c.track.kind === 'audio')
  const nameOf = (i: Item) => itemLabel(i, m.timeline.blurKind, (id) => (assets[id] ? assetName(assets[id]!) : id))
  const still = heldOf(cut)
  const shown = cut.end - cut.start
  const most = Math.max(1, Math.min(itemEnd(cut.from) - cut.from.start, itemEnd(cut.to) - cut.to.start) * (tr.align === undefined ? 2 : 1))
  const same = cuts.filter((c) => c.transition.kind === tr.kind).map((c) => c.from.id)
  const setting = (name: string, value: string | number | boolean) => changeCut({ settings: { ...tr.settings, [name]: value } }, same)
  const card = isCutKind(tr.kind) ? undefined : page(tr.kind)
  const known = isCutKind(tr.kind) || pages.some((p) => p.use === tr.kind)
  const specs: (CutSetting | SettingSpec)[] = card ? cutCardSettings(card) : settingsOf(tr.kind)

  const settingRow = (c: CutSetting | SettingSpec) => {
    const label = card ? effectWords(card, s.lang).label(c.name) : c.name === 'motionBlur' ? m.filters.motionBlur : (m.cuts.settings[c.name] ?? c.name)
    const v = tr.settings?.[c.name] ?? c.default
    if (c.kind === 'number') return <KeyedRow key={`${cut.from.id} ${c.name}`} {...NO_KEYS} id={`cut-${c.name}`} label={label} keyed={Number(v)} min={c.min} max={c.max} step={c.step ?? (card ? autoStep(c.min, c.max) : 1)} {...(card ? {} : { unit: m.properties.unit.percent })} held={held} onChange={(n) => typeof n === 'number' && setting(c.name, n)} />
    if (c.kind === 'toggle')
      return (
        <label key={c.name} className="cut-check">
          <input type="checkbox" checked={v === true} disabled={held} onChange={(e) => setting(c.name, e.target.checked)} />
          {label}
        </label>
      )
    return (
      <div key={c.name} className="prop-row">
        <span className="prop-label" title={label}>{label}</span>
        {c.kind === 'color' ? (
          <ColourField label={label} value={String(v).toLowerCase()} disabled={held} onCommit={(x) => setting(c.name, x)} />
        ) : (
          <select className="prop-select" aria-label={label} value={String(v)} disabled={held} onChange={(e) => setting(c.name, e.target.value)}>
            {c.options.map((o) => (
              <option key={o} value={o}>{(!card && m.cuts.directions[o]) || o}</option>
            ))}
          </select>
        )}
      </div>
    )
  }

  return (
    <div className="cut-inspector" data-testid="cut-inspector">
      <p className="cut-what">{cuts.length > 1 ? m.cuts.several(cuts.length) : m.cuts.between(nameOf(cut.from), nameOf(cut.to))}</p>
      {!sound && (
        <div className="prop-row">
          <span className="prop-label" title={m.cuts.kind}>{m.cuts.kind}</span>
          <select
            className="prop-select"
            aria-label={m.cuts.kind}
            value={tr.kind}
            disabled={held}
            onChange={(e) => {
              const ids = cuts.map((c) => c.from.id)
              putCut({ kind: e.target.value }, sequenceShown(useStudio.getState())!.tracks.flatMap(jointsOf).filter((j) => ids.includes(j.from.id)))
            }}
          >
            {TRANSITION_KINDS.map((k) => (
              <option key={k} value={k}>{m.cuts.kinds[k]}</option>
            ))}
            {pages.map((p) => (
              <option key={p.use} value={p.use}>{title(p.use)}</option>
            ))}
            {!known && <option value={tr.kind}>{title(tr.kind)}</option>}
          </select>
        </div>
      )}
      <KeyedRow key={cut.from.id} {...NO_KEYS} id="cut-length" label={m.cuts.length} keyed={tr.length} factor={1 / fps} min={1 / fps} max={Math.min(3, most / fps)} hi={most / fps} step={0.01} unit={m.cuts.seconds} held={held} onChange={(n) => typeof n === 'number' && changeCut({ length: Math.min(most, Math.max(1, Math.round(n))) })} />
      <div className="prop-row">
        <span className="prop-label" title={m.cuts.place}>{m.cuts.place}</span>
        <select className="prop-select" aria-label={m.cuts.place} value={tr.align ?? 'center'} disabled={held} onChange={(e) => changeCut({ align: e.target.value as 'start' | 'center' | 'end' })}>
          {(['end', 'center', 'start'] as const).map((a) => (
            <option key={a} value={a}>{m.cuts.align[a]}</option>
          ))}
        </select>
      </div>
      {specs.map(settingRow)}
      {!sound && (
        <label className="cut-check">
          <input type="checkbox" checked={tr.sound !== false} disabled={held} onChange={(e) => changeCut({ sound: e.target.checked })} />
          {m.cuts.sound}
        </label>
      )}
      {shown < tr.length && <p className="cut-note">{m.cuts.shortened(`${secs(shown, fps)} ${m.cuts.seconds}`)}</p>}
      {still && <p className="cut-note">{still.from && still.to ? m.cuts.heldBoth(secs(still.from, fps), secs(still.to, fps)) : still.from ? m.cuts.heldFrom(secs(still.from, fps)) : m.cuts.heldTo(secs(still.to, fps))}</p>}
      <button type="button" className="cut-remove" disabled={held} onClick={() => removeCut()}>
        {m.cuts.remove}
      </button>
    </div>
  )
}

/** A clip's fades: the same as its handles in the timeline. A transition at an end takes the fade's place there. */
export function FadeRows() {
  const m = useT()
  const s = useStudio()
  const held = agentBusy(s)
  const found = shownItem(s)
  const seq = sequenceShown(s)
  if (!found || !seq || !s.project) return null
  const { item, id } = found
  const fps = s.project.fps
  const len = itemEnd(item) - item.start
  const e = edgesOn(seq).get(id)
  const row = (edge: 'start' | 'end') => {
    const taken = edge === 'start' ? e?.into : e?.out
    return (
      <KeyedRow
        key={`${id} ${edge}`}
        {...NO_KEYS}
        id={edge === 'start' ? 'fade-in' : 'fade-out'}
        label={edge === 'start' ? m.cuts.fadeIn : m.cuts.fadeOut}
        keyed={(edge === 'start' ? item.fadeIn : item.fadeOut) ?? 0}
        factor={1 / fps}
        min={0}
        max={Math.min(3, len / fps)}
        hi={len / fps}
        step={0.01}
        unit={m.cuts.seconds}
        held={held || taken !== undefined}
        onChange={(n) => typeof n === 'number' && setFade(id, edge, n)}
      />
    )
  }
  return (
    <>
      {row('start')}
      {row('end')}
    </>
  )
}
