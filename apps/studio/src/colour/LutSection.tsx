// A clip's LUT (pro editor, stage 4): a .cube file of the project's `luts/` folder, and how much of it shows.
import { useEffect, useMemo, useState } from 'react'
import { api } from '../api'
import { baseName, hasPickers, pick } from '../desktop'
import { plainError } from '../errors'
import { useT } from '../i18n'
import { KeyedRow } from '../panels/KeyedRow'
import { useStudio } from '../store'
import { valueAt } from '@ovs/project/keys'
import { differs } from '../workspace/together'
import { anyHas, colours, useColourClip } from './clip'
import { clearPatch } from './edit'
import { reloadLut, useLut } from './lut'
import { fitLut } from './lutFit'
import { ResetButton } from './ResetButton'
import '../styles/colour.css'

type Card = { path: string; title?: string; size?: number; error?: string }
const nameOf = (path: string) => baseName(path).replace(/\.cube$/i, '')

/** The choice shown while the chosen clips have different ones. */
const MIXED = '\n'

/** Off by this much on average (8-bit levels), a LUT's fit still looks like it. */
const LUT_NEAR = 3

export function ColourLut() {
  const m = useT()
  const c = useColourClip()
  const dir = useStudio((s) => s.dir)
  const lang = useStudio((s) => s.lang)
  const [cards, setCards] = useState<Card[]>([])
  const [adding, setAdding] = useState(false)
  const [failed, setFailed] = useState<string | null>(null)
  const path = c?.item.color?.lut
  const lut = useLut(path)
  const id = c?.item.id
  const read = () =>
    api.get<{ luts?: Card[] }>('/api/luts').then(
      (r) => setCards(Array.isArray(r?.luts) ? r.luts : []),
      () => undefined,
    )
  useEffect(() => void read(), [dir, path])
  useEffect(() => setFailed(null), [id, path])
  const broken = lut?.state === 'failed' ? lut.error : null
  const unread = useMemo(() => (broken === null ? null : m.colour.lutUnread(plainError(broken, m))), [broken, m])
  if (!c) return null
  const color = c.item.color
  const choose = (to: string) => (to ? c.send({ lut: to }) : c.send({ lut: null, ...clearPatch(color, ['lutStrength'], colours(c)) }, { how: 'clear' }))
  const strength = color?.lutStrength ?? 1
  const mixed = colours(c).some((v) => v?.lut !== path)
  const add = async () => {
    const files = await pick({ kind: 'lutFile', lang })
    if (!files.length) return
    setAdding(true)
    setFailed(null)
    try {
      const { luts } = await api.post<{ luts: Card[] }>('/api/luts', { paths: files })
      await read()
      if (luts[0]) {
        reloadLut(luts[0].path)
        choose(luts[0].path)
      }
    } catch (e) {
      setFailed(m.colour.lutFailed(plainError(e, m)))
    } finally {
      setAdding(false)
    }
  }
  // An adjustment clip is previewed with an SVG filter, which has no LUT (lutFit.ts).
  const onAdjustment = c.item.type === 'adjustment'
  const usable = cards.filter((k) => !k.error || k.path === path)
  const bad = failed ?? unread
  return (
    <div className="colour-lut">
      <div className="colour-lut-row">
        <select aria-label={m.colour.lut} data-testid="lut-choice" value={mixed ? MIXED : (path ?? '')} disabled={c.held} onFocus={() => void read()} onChange={(e) => e.target.value !== MIXED && choose(e.target.value)}>
          {mixed && <option value={MIXED}>–</option>}
          <option value="">{m.colour.noLut}</option>
          {path !== undefined && !usable.some((k) => k.path === path) && <option value={path}>{nameOf(path)}</option>}
          {usable.map((k) => (
            <option key={k.path} value={k.path}>
              {nameOf(k.path)}
            </option>
          ))}
        </select>
        {hasPickers() && (
          <button type="button" disabled={c.held || adding} onClick={() => void add()}>
            {m.colour.addLut}
          </button>
        )}
        <ResetButton label={m.colour.resetOne(m.colour.lut)} disabled={c.held || !anyHas(c, ['lut'])} onClick={() => choose('')} />
      </div>
      {bad && (
        <p role="alert" className="colour-bad">
          {bad}
        </p>
      )}
      {onAdjustment && lut?.state === 'ready' && <p className="colour-hint">{fitLut(lut.pixels).off < LUT_NEAR ? m.colour.lutNear : m.colour.lutFar}</p>}
      {path === undefined && !bad && usable.length === 0 && <p className="colour-hint">{hasPickers() ? m.colour.lutHint : m.colour.lutHintBrowser}</p>}
      {path !== undefined && (
        <KeyedRow
          key={c.item.id}
          id="lutStrength"
          label={m.colour.strength}
          keyed={strength}
          mixed={differs(valueAt(strength, c.keyFrame), c.others, 'color', 'lutStrength', c.playhead)}
          keyFrame={c.keyFrame}
          range={c.range}
          onItem={c.onItem}
          min={0}
          max={100}
          step={1}
          factor={100}
          unit={m.properties.unit.percent}
          held={c.held}
          timelineOf={c.timelineOf}
          playhead={c.playhead}
          onJump={c.jump}
          onChange={(next, change) => c.send({ lutStrength: next === 1 ? null : next }, change)}
        />
      )}
    </div>
  )
}
