// The inspector's part for captions: the words of the line chosen and how they look, set for the whole track or only for
// the lines chosen. It takes no props and shows nothing when no caption is chosen.
import { useEffect, useRef, useState } from 'react'
import { CaptionLookSchema, followsWords, freshDy, lookOf, wordPieces, type CaptionLook } from '@ovs/project'
import { drawCaption, shownLook, type ShownLook } from '@ovs/scene/caption'
import { useT } from '../i18n'
import { ColourField } from '../panels/ColourField'
import { agentBusy, useStudio } from '../store'
import { edit, lineNow } from './edit'
import { Choice, FontRow, NumberRow, Row } from './rows'
import { setText } from './lines'
import { SpokenWord } from './SpokenWord'
import { placeOf, useWordsKept } from './waiting'
import { chosenCaptions, lookPlan, PRESETS, presetLook, withPreset, type PresetId } from './look'
import '../styles/words.css'

type Num = 'size' | 'weight' | 'outline' | 'backgroundOpacity' | 'dx' | 'dy' | 'width'
type Scope = 'track' | 'lines'
/** Kept while the window is open: someone styling line after line stays on "This line". */
let lastScope: Scope = 'track'

/** Whether a caption is what is chosen: when the inspector shows this part. */
export const captionChosen = (s: ReturnType<typeof useStudio.getState>): boolean => {
  const seq = s.currentSequence ? s.sequences.get(s.currentSequence) : undefined
  return !!seq && chosenCaptions(seq, s.selection.slice(0, 1)).length > 0
}

export function CaptionInspector() {
  const m = useT()
  const w = m.words
  const project = useStudio((s) => s.project)
  const seq = useStudio((s) => (s.currentSequence ? s.sequences.get(s.currentSequence) : undefined))
  const selection = useStudio((s) => s.selection)
  const busy = useStudio(agentBusy)
  const [scope, setScope] = useState<Scope>(lastScope)
  const place = useStudio(placeOf)
  const chosen = seq ? chosenCaptions(seq, selection) : []
  const one = chosen[0]
  if (!project || !one) return null
  const frame = { width: project.width, height: project.height }
  const held = busy || chosen.some((c) => c.track.locked)
  const l = w.look
  const look = scope === 'track' ? (one.track.look ?? {}) : (lookOf(one.track, one.item) ?? {})
  const shown = shownLook(look, frame)
  const own = chosen.some((c) => c.item.look)
  /** How each of them looks now, where the change goes: the lines, or their tracks. */
  const looks = (scope === 'track' ? [...new Set(chosen.map((c) => c.track))].map((t) => t.look ?? {}) : chosen.map((c) => lookOf(c.track, c.item) ?? {})).map((x) => shownLook(x, frame))
  const mixed = (key: keyof ShownLook) => looks.some((x) => x[key] !== shown[key])

  const change = (next: Parameters<typeof lookPlan>[3], where = scope) =>
    edit((s) => lookPlan(s, chosenCaptions(s, selection), where, next), 'captionLook')
  const set = (patch: CaptionLook) => void change((now) => ({ ...now, ...patch }))
  // Dragged with several chosen: each by the same amount, from its own.
  const by = (key: Num, d: number, min: number, max: number) =>
    void change((now, c) => ({ ...now, [key]: Math.min(max, Math.max(min, shownLook((scope === 'track' ? c.track.look : lookOf(c.track, c.item)) ?? {}, frame)[key] + d)) }))
  const number = (key: Num, min: number, max: number, unit?: string) => (
    <NumberRow key={`${one.item.id} ${key}`} label={l[key]} value={shown[key]} min={min} max={max} unit={unit} held={held} fit={(v) => CaptionLookSchema.shape[key].safeParse(v).success} mixed={mixed(key)} onChange={(v, d) => (d !== undefined && mixed(key) ? by(key, d, min, max) : set({ [key]: v }))} />
  )
  // At another place the distance from it begins anew: what raises words at the bottom would push them off the top.
  const placed = (place: ShownLook['place']): CaptionLook => {
    const dy = freshDy(place, frame)
    return { place, ...(dy !== shown.dy ? { dy } : {}) }
  }
  const choice = <K extends 'place' | 'align'>(key: K, options: readonly ShownLook[K][]) => (
    <Row label={l[key]}>
      <Choice label={l[key]} value={shown[key]} options={options.map((o) => ({ id: o, name: (l[`${key}s`] as Record<string, string>)[o]! }))} held={held} onChange={(o) => set(key === 'place' ? placed(o as ShownLook['place']) : { [key]: o })} />
    </Row>
  )
  return (
    <div className="props-panel words-look">
      {chosen.length === 1 && <Words key={`${place} ${one.item.id}`} id={one.item.id} text={one.item.text} held={held} />}
      <section aria-label={l.title}>
        <Choice
          label={l.appliesTo}
          value={scope}
          options={[{ id: 'track', name: l.track }, { id: 'lines', name: l.lines(chosen.length) }]}
          held={false}
          onChange={(v) => setScope((lastScope = v))}
        />
        {held && !busy && <p className="words-note">{l.locked}</p>}
        <div className="words-presets">
          {PRESETS.map((p) => (
            <Preset key={p.id} id={p.id} name={{ ...l.presets, ...m.spoken.presets }[p.id]} held={held} onPick={() => void change((now) => withPreset(now, p.id, frame))} />
          ))}
        </div>
      </section>
      <section aria-label={l.words}>
        <h3>{l.words}</h3>
        <FontRow label={l.font} value={shown.font} mixed={mixed('font')} held={held} onChange={(font) => set({ font })} />
        {number('size', 8, 400, 'px')}
        {number('weight', 100, 900)}
        <Row label={l.color}>
          <ColourField label={l.color} value={shown.color} disabled={held} onCommit={(color) => set({ color })} />
        </Row>
        {number('outline', 0, 40, 'px')}
        <Row label={l.outlineColor}>
          <ColourField label={l.outlineColor} value={shown.outlineColor} disabled={held || shown.outline === 0} onCommit={(outlineColor) => set({ outlineColor })} />
        </Row>
        <Row label={l.shadow}>
          <input type="checkbox" aria-label={l.shadow} checked={shown.shadow} disabled={held} onChange={(e) => set({ shadow: e.target.checked })} />
        </Row>
      </section>
      <SpokenWord lines={scope === 'track' ? chosenCaptions(seq!, seq!.tracks.filter((x) => chosen.some((c) => c.track.id === x.id)).flatMap((x) => x.items.map((i) => i.id))) : chosen} shown={shown} held={held} onChange={set} />
      <section aria-label={l.box}>
        <h3>{l.box}</h3>
        <Row label={l.background}>
          <input
            type="checkbox"
            aria-label={l.background}
            checked={shown.background !== '' && shown.backgroundOpacity > 0}
            disabled={held}
            onChange={(e) => set(e.target.checked ? { background: shown.background || '#000000', backgroundOpacity: shown.backgroundOpacity || 70 } : { backgroundOpacity: 0 })}
          />
        </Row>
        {shown.background !== '' && shown.backgroundOpacity > 0 && (
          <>
            <Row label={l.boxColor}>
              <ColourField label={l.boxColor} value={shown.background} disabled={held} onCommit={(background) => set({ background })} />
            </Row>
            {number('backgroundOpacity', 0, 100, '%')}
          </>
        )}
      </section>
      <section aria-label={l.position}>
        <h3>{l.position}</h3>
        {choice('place', ['top', 'middle', 'bottom'])}
        {choice('align', ['left', 'center', 'right'])}
        {number('dx', -frame.width, frame.width, 'px')}
        {number('dy', -frame.height, frame.height, 'px')}
        {number('width', 10, 100, '%')}
      </section>
      {scope === 'lines' && own && one.track.look !== undefined && (
        <button type="button" disabled={held} onClick={() => void change(() => null, 'lines')}>
          {l.asTrack}
        </button>
      )}
    </div>
  )
}

/** The words of the line, kept when the focus leaves them; Escape puts back what was there. */
function Words({ id, text, held }: { id: string; text: string; held: boolean }) {
  const w = useT().words
  const [draft, setDraft] = useState<string | null>(null)
  useWordsKept({ item: id }, () => (draft === text ? null : draft))
  const save = () => {
    const changed = draft !== null && draft !== text
    // An agent works: what was typed waits here.
    if (changed && useStudio.getState().refusedNow()) return
    if (changed)
      edit((s) => {
        const l = lineNow(s, id)
        return l ? setText(s, l, draft) : null
      })
    setDraft(null)
  }
  return (
    <textarea
      className="words-look-text"
      aria-label={w.text}
      rows={2}
      value={draft ?? text}
      disabled={held && draft === null}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={save}
      onKeyDown={(e) => {
        if (e.key !== 'Escape' || draft === null) return
        e.stopPropagation()
        setDraft(null)
      }}
    />
  )
}

/** How wide a name is in letters: a Chinese, Japanese or Korean one counts as two. */
const letters = (s: string): number => [...s].reduce((n, c) => n + (/[\p{Script=Han}\p{Script=Hangul}\p{Script=Hiragana}\p{Script=Katakana}]/u.test(c) ? 2 : 1), 0)

/** The look's name, drawn in it: smaller where a longer name would not stay on one line of its tile. */
function Preset({ id, name, held, onPick }: { id: PresetId; name: string; held: boolean; onPick(): void }) {
  const band = useRef<HTMLSpanElement>(null)
  useEffect(() => {
    // As in a picture where words are 18 px, in the middle of the tile.
    const look = { size: 18, ...presetLook(id, { width: 346, height: 346 }) }
    // One that shows the word being said: as it is while the last one is.
    const words = followsWords(look) ? wordPieces(name) : undefined
    if (band.current) drawCaption(band.current, name, { ...look, size: look.size * Math.min(1, 7 / letters(name)), place: 'middle', width: 100 }, { width: 96, height: 44 }, words && { words, at: words.length - 1 })
  }, [id, name])
  return (
    <button type="button" className="words-preset" aria-label={name} title={name} disabled={held} onClick={onPick}>
      <span className="words-preset-name">
        <span ref={band} />
      </span>
    </button>
  )
}
