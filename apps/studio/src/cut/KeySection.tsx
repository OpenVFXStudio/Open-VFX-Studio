// The Chroma key section: takes a colour (a green screen) out of a clip's picture. The colour is picked on the picture
// itself (CutTools.tsx); range, edge and spill are plain numbers.
import { useT } from '../i18n'
import { ColourField } from '../panels/ColourField'
import { KeyedRow } from '../panels/KeyedRow'
import { agentBusy, useStudio } from '../store'
import { cutItem, setChroma, setTool, useCut } from './state'
import '../styles/cut.css'

/** The screens a studio has, as they come out of a camera. */
const SCREENS = { green: '#00b140', blue: '#0047bb' } as const
const NUMBERS = ['range', 'edge', 'spill'] as const

export function KeySection() {
  const m = useT()
  useStudio((s) => s.sequences)
  useStudio((s) => s.selection)
  const held = useStudio(agentBusy)
  const picking = useCut((s) => s.tool?.kind === 'pick' && !s.tool.for)
  const f = cutItem(useStudio.getState())
  if (!f || f.item.type !== 'clip') return null
  const { item } = f
  const c = item.chroma
  const pick = (
    <button type="button" className={picking ? 'prop-toggle on' : 'prop-toggle'} aria-pressed={picking} title={m.cut.pickWhy} disabled={held} onClick={() => setTool(picking ? null : { kind: 'pick', item: item.id })}>
      {m.cut.pick}
    </button>
  )
  return (
    <div className="cut-section">
      {!c ? (
        <>
          <p className="cut-hint">{m.cut.keyHint}</p>
          <div className="cut-row">
            {pick}
            {(Object.keys(SCREENS) as (keyof typeof SCREENS)[]).map((k) => (
              <button key={k} type="button" className="prop-toggle" disabled={held} onClick={() => setChroma(f, { color: SCREENS[k] })}>
                <span className="cut-swatch" style={{ background: SCREENS[k] }} />
                {m.cut.screen[k]}
              </button>
            ))}
          </div>
        </>
      ) : (
        <>
          <div className="cut-row">
            <ColourField label={m.cut.keyColour} value={c.color} disabled={held} onCommit={(color) => setChroma(f, { color })} />
            {pick}
            <button type="button" className="prop-toggle cut-end" disabled={held} onClick={() => setChroma(f, null)}>
              {m.cut.removeKey}
            </button>
          </div>
          {NUMBERS.map((k) => (
            <KeyedRow
              key={`${item.id} ${k}`}
              id={`chroma-${k}`}
              label={m.cut[k]}
              keyed={c[k]}
              keyFrame={0}
              range={{ from: 0, to: 0 }}
              onItem
              factor={100}
              min={0}
              max={100}
              step={1}
              unit={m.properties.unit.percent}
              held={held}
              keys={false}
              onChange={(v) => typeof v === 'number' && setChroma(f, { [k]: v })}
              onJump={() => undefined}
            />
          ))}
        </>
      )}
    </div>
  )
}
