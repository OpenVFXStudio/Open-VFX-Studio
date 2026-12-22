// The Masks section: the shapes drawn on a clip, a scene or an adjustment clip. What lies in them stays; an inverted one
// is a hole. The chosen shape has its handles on the preview (CutTools.tsx) and its numbers here, each with keys.
import { useEffect } from 'react'
import { itemEnd, SHAPES_MAX, type Shape } from '@ovs/project'
import { itemKeyFrame, itemTimelineFrame } from '@ovs/project/resolve'
import { useT } from '../i18n'
import { KeyedRow } from '../panels/KeyedRow'
import { agentBusy, useStudio } from '../store'
import { chooseShape, cutItem, setShapes, setTool, useCut } from './state'
import { FollowTools } from '../track/FollowTools'
import { hasKeyAt, numberOf, shapeName, toggleLie, type ShapeKind, type ShapeNumber } from './shapes'
import '../styles/cut.css'

const ICONS: Record<ShapeKind, string> = { rect: 'M4 6h16v12H4z', ellipse: 'M12 6c5 0 8 2.7 8 6s-3 6-8 6-8-2.7-8-6 3-6 8-6z', pen: 'M5 18l3-11 11-2-3 10zM5 18l6-6' }
const KINDS = ['rect', 'ellipse', 'pen'] as const

const Icon = ({ d }: { d: string }) => (
  <svg className="cut-icon" viewBox="0 0 24 24" aria-hidden="true">
    <path d={d} />
  </svg>
)

export function ShapesSection() {
  const m = useT()
  useStudio((s) => s.sequences)
  useStudio((s) => s.selection)
  const playhead = useStudio((s) => s.playhead)
  const held = useStudio(agentBusy)
  const project = useStudio((s) => s.project)
  const tool = useCut((s) => s.tool)
  const chosen = useCut((s) => s.chosen)
  const f = cutItem(useStudio.getState())
  const id = f?.item.id
  // The handles are there while this section is: folded away, or another item chosen, they go.
  useEffect(() => {
    if (id && f?.item.shapes?.length && useCut.getState().chosen?.item !== id) chooseShape(id, f.item.shapes[0]!.id)
    return () => {
      useCut.setState({ chosen: null, draft: null })
      if (useCut.getState().tool?.kind === 'draw') setTool(null)
    }
  }, [id])
  if (!f || !project) return null
  const { item } = f
  const shapes = item.shapes ?? []
  const s = chosen?.item === item.id ? shapes.find((x) => x.id === chosen.shape) : undefined
  const keyFrame = itemKeyFrame(item, playhead - item.start)
  const onItem = playhead >= item.start && playhead < itemEnd(item)
  const ends = [itemKeyFrame(item, 0), itemKeyFrame(item, itemEnd(item) - item.start - 1)]
  const range = { from: Math.min(...ends), to: Math.max(...ends) }
  const put = (next: Shape) => setShapes(f, shapes.map((x) => (x.id === next.id ? next : x)))
  const row = (k: ShapeNumber, label: string, spec: { min: number; max: number; lo: number; hi: number; unit: string }) =>
    s && (
      <KeyedRow
        key={k}
        id={`shape-${k}`}
        label={label}
        keyed={numberOf(s, k)}
        keyFrame={keyFrame}
        range={range}
        onItem={onItem}
        step={1}
        held={held}
        onChange={(v) => put({ ...s, [k]: v })}
        onJump={(at) => {
          const to = itemTimelineFrame(item, at)
          if (to !== null) useStudio.getState().setPlayhead(to)
        }}
        timelineOf={(at) => itemTimelineFrame(item, at)}
        playhead={playhead}
        {...spec}
      />
    )
  const { px, degrees } = m.properties.unit
  const [W, H] = [project.width, project.height]
  const keyed = !!s && hasKeyAt(s, keyFrame)
  return (
    <div className="cut-section">
      <p className="cut-hint">{shapes.length === 0 ? (item.type === 'adjustment' ? m.cut.shapesHintAdjustment : m.cut.shapesHint) : m.cut.drawMore}</p>
      <div className="cut-row" role="group" aria-label={m.cut.draw}>
        {KINDS.map((k) => {
          const on = tool?.kind === 'draw' && tool.item === item.id && tool.shape === k
          return (
            <button key={k} type="button" className={on ? 'prop-toggle on' : 'prop-toggle'} aria-pressed={on} disabled={held || !onItem || shapes.length >= SHAPES_MAX} onClick={() => setTool(on ? null : { kind: 'draw', item: item.id, shape: k })}>
              <Icon d={ICONS[k]} />
              {m.cut.kind[k]}
            </button>
          )
        })}
      </div>
      {shapes.length > 0 && (
        <ul className="cut-list" aria-label={m.cut.shapes}>
          {shapes.map((x) => {
            const name = shapeName(shapes, x.id, m)
            return (
              <li key={x.id} className={x.id === s?.id ? 'on' : undefined}>
                <button type="button" className="cut-name" aria-pressed={x.id === s?.id} onClick={() => chooseShape(item.id, x.id)}>
                  <Icon d={ICONS[x.kind]} />
                  {name}
                </button>
                <button type="button" className={x.invert ? 'prop-toggle on' : 'prop-toggle'} aria-pressed={x.invert === true} aria-label={m.cut.invertOf(name)} title={m.cut.invertWhy} disabled={held} onClick={() => put(x.invert ? without(x) : { ...x, invert: true })}>
                  {m.cut.invert}
                </button>
                <button type="button" className="icon" aria-label={m.cut.remove(name)} title={m.cut.remove(name)} disabled={held} onClick={() => setShapes(f, shapes.filter((y) => y.id !== x.id))}>
                  <Icon d="M6 6l12 12M18 6L6 18" />
                </button>
              </li>
            )
          })}
        </ul>
      )}
      {s && (
        <>
          {row('feather', m.cut.feather, { min: 0, max: 200, lo: 0, hi: 1000, unit: px })}
          {row('x', m.properties.x, { min: -W, max: W, lo: -Infinity, hi: Infinity, unit: px })}
          {row('y', m.properties.y, { min: -H, max: H, lo: -Infinity, hi: Infinity, unit: px })}
          {row('w', m.properties.scaleX, { min: 0, max: 2 * W, lo: 0, hi: Infinity, unit: px })}
          {row('h', m.properties.scaleY, { min: 0, max: 2 * H, lo: 0, hi: Infinity, unit: px })}
          {row('rotation', m.properties.rotation, { min: -180, max: 180, lo: -Infinity, hi: Infinity, unit: degrees })}
          <div className="cut-row">
            <button type="button" className={keyed ? 'prop-toggle on' : 'prop-toggle'} aria-pressed={keyed} title={m.cut.keyLieWhy} disabled={held || !onItem} onClick={() => put(toggleLie(s, keyFrame))}>
              <Icon d="M12 5l7 7-7 7-7-7z" />
              {m.cut.keyLie}
            </button>
          </div>
          <FollowTools target={{ item: item.id, shape: s.id }} />
        </>
      )}
    </div>
  )
}

function without({ invert: _invert, ...s }: Shape): Shape {
  return s
}
