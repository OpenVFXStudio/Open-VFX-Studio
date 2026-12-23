// The inspector's part for a scene with fields: its words, colours, font, size, place and timing as controls. It takes no
// props and shows nothing for a scene without any.
import { useEffect, useState } from 'react'
import { textWords } from '../cardWords'
import { useT } from '../i18n'
import { ColourField } from '../panels/ColourField'
import { agentBusy, useStudio } from '../store'
import { setDraft } from './draft'
import { PLACES, type Field } from './fields'
import { Choice, FontRow, NumberRow, Row } from './rows'
import type { SceneItem } from '@ovs/project'
import { othersOf, useChosen } from '../workspace/together'
import { sceneIn, setSceneProps, useSceneCard, useSceneCards } from './sceneText'
import { placeOf, useWordsKept } from './waiting'
import '../styles/words.css'

export { forgetHeaders } from './sceneText'

const chosenScene = (s: ReturnType<typeof useStudio.getState>) => sceneIn(s.currentSequence ? s.sequences.get(s.currentSequence) : undefined, s.selection[0])
/** Whether a scene is what is chosen: when the inspector shows this part. */
export const sceneChosen = (s: ReturnType<typeof useStudio.getState>): boolean => chosenScene(s) !== null

export function TextFields() {
  const m = useT().words.texts
  const lang = useStudio((s) => s.lang)
  const seq = useStudio((s) => (s.currentSequence ? s.sequences.get(s.currentSequence) : undefined))
  const id = useStudio((s) => s.selection[0])
  const busy = useStudio(agentBusy)
  const place = useStudio(placeOf)
  const on = sceneIn(seq, id)
  const card = useSceneCard(on?.item.src)
  useChosen()
  const others = id === undefined ? [] : othersOf(useStudio.getState(), id, (c) => c.item.type === 'scene').map((c) => c.item as SceneItem)
  const cards = useSceneCards([...new Set(others.map((o) => o.src))])
  // What was typed for another item is not shown over this one.
  useEffect(() => () => setDraft(null), [id])
  if (!on || !card?.fields?.length) return null
  const { item } = on
  const words = textWords(card, item.src, lang)
  const held = busy || on.track.locked === true
  const value = (f: Field): unknown => item.props[f.name] ?? card.props[f.name]
  /** The other chosen texts that have the same setting, with its value there. The words are each text's own. */
  const same = (f: Field): { item: SceneItem; f: Field; v: unknown }[] =>
    f.kind === 'text'
      ? []
      : others.flatMap((o) => {
          const of = cards.get(o.src)
          const mine = of?.fields?.find((x) => x.name === f.name && x.kind === f.kind)
          return of && mine ? [{ item: o, f: mine, v: o.props[f.name] ?? of.props[f.name] }] : []
        })
  const mixed = (f: Field): boolean => same(f).some((o) => o.v !== value(f))
  /** `by`: how far a number was dragged: the others go as far, each from its own. */
  const set = (f: Field, v: unknown, by?: number) => {
    setDraft(null)
    const also = same(f).flatMap((o): [string, Record<string, unknown>][] => {
      if (o.f.kind === 'number') {
        const to = by !== undefined && typeof o.v === 'number' ? o.v + by : (v as number)
        return [[o.item.id, { [f.name]: Math.min(o.f.max, Math.max(o.f.min, Number(to.toFixed(4)))) }]]
      }
      if (o.f.kind === 'choice' && !o.f.options.some((x) => x.value === v)) return []
      return [[o.item.id, { [f.name]: v }]]
    })
    setSceneProps(item.id, { [f.name]: v }, new Map(also))
  }
  const live = (f: Field, v: unknown) => setDraft({ item: item.id, props: { [f.name]: v } })
  const control = (f: Field) => {
    const label = words.label(f)
    const v = value(f)
    const text = typeof v === 'string' ? v : ''
    switch (f.kind) {
      case 'text':
        return <TextRow key={`${place} ${item.id} ${f.name}`} field={{ item: item.id, prop: f.name }} label={label} value={text} lines={f.lines ?? 1} held={held} onLive={(t) => live(f, t)} onChange={(t) => set(f, t)} onLeave={() => setDraft(null)} />
      case 'number':
        return <NumberRow key={`${item.id} ${f.name}`} label={label} value={typeof v === 'number' ? v : f.min} min={f.min} max={f.max} step={f.step ?? 1} unit={f.unit === 's' ? m.seconds : f.unit} held={held} mixed={mixed(f)} onLive={(n) => live(f, n)} onChange={(n, by) => set(f, n, by)} />
      case 'font':
        return <FontRow key={f.name} label={label} value={text} mixed={mixed(f)} held={held} onChange={(t) => set(f, t)} />
      case 'color':
        return (
          <Row key={f.name} label={label}>
            <ColourField label={label} value={text || '#ffffff'} disabled={held} onCommit={(c) => set(f, c)} />
          </Row>
        )
      case 'toggle':
        return (
          <Row key={f.name} label={label}>
            <input type="checkbox" aria-label={label} checked={v === true} disabled={held} onChange={(e) => set(f, e.target.checked)} />
          </Row>
        )
      case 'choice':
        return (
          <Row key={f.name} label={label}>
            <Choice label={label} value={text} options={f.options.map((o) => ({ id: o.value, name: words.option(f, o) }))} held={held} onChange={(o) => set(f, o)} />
          </Row>
        )
      case 'place':
        return (
          <Row key={f.name} label={label}>
            <span role="radiogroup" aria-label={label} className="words-place">
              {PLACES.map((p) => (
                <label key={p} title={m.places[p]} className={v === p ? 'on' : undefined}>
                  <input type="radio" name={`place-${item.id}-${f.name}`} aria-label={m.places[p]} checked={v === p} disabled={held} onChange={() => set(f, p)} />
                </label>
              ))}
            </span>
          </Row>
        )
    }
  }
  const first = card.fields.filter((f) => f.kind === 'text')
  const rest = card.fields.filter((f) => f.kind !== 'text')
  return (
    <section className="words-fields" aria-label={m.fields}>
      <h3>{words.title}</h3>
      {first.map(control)}
      {rest.map(control)}
    </section>
  )
}

/** Words over the whole width; kept when the focus leaves them (or Enter, in one line). Escape puts back what was there. */
function TextRow({ field, label, value, lines, held, onLive, onChange, onLeave }: { field: { item: string; prop: string }; label: string; value: string; lines: number; held: boolean; onLive(v: string): void; onChange(v: string): void; onLeave(): void }) {
  const [draft, setText] = useState<string | null>(null)
  useWordsKept(field, () => (draft === value ? null : draft))
  const save = () => {
    const changed = draft !== null && draft !== value
    // An agent works: what was typed waits here.
    if (changed && useStudio.getState().refusedNow()) return
    if (changed) onChange(draft)
    else onLeave()
    setText(null)
  }
  return (
    <label className="words-field-text">
      <span className="prop-label" title={label}>{label}</span>
      <textarea
        aria-label={label}
        rows={lines}
        value={draft ?? value}
        disabled={held && draft === null}
        onChange={(e) => {
          const v = lines > 1 ? e.target.value : e.target.value.replace(/\n/g, ' ')
          setText(v)
          onLive(v)
        }}
        onBlur={save}
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing) return
          if (e.key === 'Enter' && (lines === 1 || e.ctrlKey || e.metaKey)) {
            e.preventDefault()
            save()
          } else if (e.key === 'Escape' && draft !== null) {
            e.stopPropagation()
            setText(null)
            onLeave()
          }
        }}
      />
    </label>
  )
}
