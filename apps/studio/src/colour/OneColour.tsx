// "One colour only": what the clip's colour changes, kept to the parts of the picture near one colour (@ovs/project
// pick.ts). The colour is picked on the picture (cut/CutTools.tsx, the chroma key's eyedropper).
import { useEffect } from 'react'
import { valueAt } from '@ovs/project/keys'
import { PICK_DEFAULTS, PICK_KEYS } from '@ovs/project/pick'
import { setTool, useCut } from '../cut/state'
import { useT } from '../i18n'
import { ColourField } from '../panels/ColourField'
import { KeyedRow } from '../panels/KeyedRow'
import { differs } from '../workspace/together'
import { colours, useColourClip } from './clip'
import { clearPatch, isPlain } from './edit'
import { showPicked, useColourLive } from './live'
import { ResetButton } from './ResetButton'
import '../styles/colour.css'
import '../styles/filters.css'

const NUMBERS = [
  ['pickRange', 'range'],
  ['pickEdge', 'edge'],
] as const

export function OneColour() {
  const m = useT()
  const c = useColourClip()
  const picking = useCut((s) => s.tool?.kind === 'pick' && s.tool.for === 'grade')
  const shown = useColourLive((s) => s.picked)
  const id = c?.item.id
  // Another clip, or the section closed: the picture is whole again, and the eyedropper is put down.
  useEffect(
    () => () => {
      showPicked(null)
      const { tool } = useCut.getState()
      if (tool?.kind === 'pick' && tool.for === 'grade') setTool(null)
    },
    [id],
  )
  if (!c) return null
  const { item } = c
  const color = item.color
  const on = color?.pick !== undefined
  const showing = on && shown === item.id
  const toggle = (label: string, why: string, pressed: boolean, disabled: boolean, click: () => void) => (
    <button type="button" className={pressed ? 'prop-toggle on' : 'prop-toggle'} aria-pressed={pressed} title={why} disabled={disabled} onClick={click}>
      {label}
    </button>
  )
  const t = m.filters.oneColour
  return (
    <div className="one-colour" data-testid="one-colour">
      {!on && <p className="colour-hint">{t.hint}</p>}
      <div className="one-colour-row">
        {on && <ColourField label={t.colour} value={color.pick!} disabled={c.held} onCommit={(pick) => c.send({ pick })} />}
        {toggle(m.cut.pick, t.pickWhy, picking, c.held || !c.onItem, () => setTool(picking ? null : { kind: 'pick', item: item.id, for: 'grade' }))}
        {on && toggle(m.cut.invert, t.invertWhy, color.pickInvert === true, c.held, () => c.send({ pickInvert: color.pickInvert ? null : true }))}
        {on && toggle(t.show, t.showWhy, showing, false, () => showPicked(showing ? null : item.id))}
        {on && (
          <ResetButton
            label={m.colour.resetOne(t.title)}
            disabled={c.held}
            onClick={() => {
              showPicked(null)
              c.send(clearPatch(color, PICK_KEYS, colours(c)), { how: 'clear' })
            }}
          />
        )}
      </div>
      {on &&
        NUMBERS.map(([key, name]) => (
          <KeyedRow
            key={`${item.id} ${key}`}
            id={key}
            label={m.cut[name]}
            keyed={color[key] ?? PICK_DEFAULTS[name]}
            mixed={differs(valueAt(color[key] ?? PICK_DEFAULTS[name], c.keyFrame), c.others, 'color', key, c.playhead)}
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
            onChange={(next, change) => c.send({ [key]: next }, change)}
          />
        ))}
      {on && isPlain(color) && <p className="colour-hint">{t.next}</p>}
    </div>
  )
}
