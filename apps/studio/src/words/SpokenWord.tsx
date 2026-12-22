// The word being said, in the inspector of a caption: how it stands out, and where the words' times come from when a line
// has none.
import { evenWords, followsWords, type CaptionLook, type Plan, type Sequence } from '@ovs/project'
import type { ShownLook } from '@ovs/scene/caption'
import { SPOKEN_COLOR } from '@ovs/scene/caption-spoken'
import { useT } from '../i18n'
import { ColourField } from '../panels/ColourField'
import { edit } from './edit'
import { Choice, Row } from './rows'
import type { Chosen } from './look'
import { WordTimesFromSound } from './WordTimesFromSound'

/** Of these lines, those with words whose times nobody knows. */
export const withoutTimes = (lines: readonly Chosen[]): Chosen[] => lines.filter((c) => !c.item.words && c.item.text.trim() !== '')

/** Gives lines without word times their own, shared out by the length of the words. */
export function evenTimes(seq: Sequence, ids: readonly string[]): Plan {
  const want = new Set(ids)
  const ops: Plan['ops'] = []
  for (const track of seq.tracks)
    for (const item of track.items) {
      if (track.locked || item.type !== 'caption' || !want.has(item.id) || item.words) continue
      const words = evenWords(item.text, item.duration)
      if (words) ops.push({ op: 'setItem', sequence: seq.id, item: item.id, patch: { words }, expect: item.version })
    }
  return { ops }
}

/** `lines`: those the look is for. `shown`: the look as it is drawn. */
export function SpokenWord({ lines, shown, held, onChange }: { lines: readonly Chosen[]; shown: ShownLook; held: boolean; onChange(patch: CaptionLook): void }) {
  const t = useT().spoken
  const missing = followsWords(shown) ? withoutTimes(lines) : []
  const even = () => void edit((s) => evenTimes(s, missing.map((c) => c.item.id)), 'wordTimes')
  const own = shown.spokenColor || (shown.spoken === 'size' ? shown.color : shown.spoken === 'none' ? '' : SPOKEN_COLOR[shown.spoken])
  return (
    <section aria-label={t.title}>
      <h3>{t.title}</h3>
      <Row label={t.shows}>
        <Choice label={t.shows} value={shown.spoken} options={(['none', 'color', 'box', 'size'] as const).map((id) => ({ id, name: t.ways[id] }))} held={held} onChange={(spoken) => onChange({ spoken })} />
      </Row>
      {own !== '' && (
        <Row label={t.color}>
          <ColourField label={t.color} value={own} disabled={held} onCommit={(spokenColor) => onChange({ spokenColor })} />
        </Row>
      )}
      <Row label={t.reveal}>
        <input type="checkbox" aria-label={t.reveal} checked={shown.reveal} disabled={held} onChange={(e) => onChange({ reveal: e.target.checked })} />
      </Row>
      {missing.length > 0 && (
        <>
          <p className="words-note">{t.missing(missing.length)}</p>
          <div className="words-times">
            <WordTimesFromSound lines={missing} held={held} even={even} />
            <button type="button" title={t.evenHint} disabled={held} onClick={even}>
              {t.even}
            </button>
          </div>
        </>
      )}
    </section>
  )
}
