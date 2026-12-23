// The keyframe graph (pro editor, stage 5): under the timeline, on the timeline's own time axis, the curves of the
// chosen clip's keyed values. A list of them at the left (as wide as the track headers), the curves at the right, over
// both a bar with the keys' steps, the named curves and what the value and its speed are (GraphBar.tsx). The pointer is
// usePlot.ts, what an edit does plan.ts.
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { CURVES, isKeyed, itemEnd, valueAt, type Curve } from '@ovs/project'
import { effectWords } from '../cardWords'
import { useEffectCatalog } from '../effectCatalog'
import { useT } from '../i18n'
import { EmptyState } from '../panels/EmptyState'
import { agentBusy, useStudio } from '../store'
import { xOf, zoomView } from '../timeline/hitTest'
import { shortTime } from '../timeline/time'
import { RULER_H } from '../timeline/hitTest'
import { rowOfTrack } from '../timeline/rows'
import { useShownView } from '../timeline/viewHandle'
import { ContextMenu, isMenuKey, menuAtAnchor, menuAtElement, type MenuAt, type MenuItem } from '../ui/ContextMenu'
import { Leave } from '../ui/Leave'
import { wheelMove, wheelZoom } from '../ui/wheel'
import { curvePath, dots, fitSpans, grips, scrolled, spanOf, ticks, zoomed, type Plot, type Span, type Spans } from './geometry'
import { CurveButtons, Icon, pace, Readings, Steps, written } from './GraphBar'
import { GRAPH_ICON } from './icon'
import { addKey, curveShown, deleteKeys, isPicked, keysOf, moveKeys, pickedCount, setValue, type Picked, type Planned } from './plan'
import { applyKeys, copyKeysNow, curveNow, keyedItem, pasteKeysNow, pickKeys, picksOf, useGraph, type Found } from './state'
import { usePlot, type InHand } from './usePlot'
import { linesOf, partsOf, type EffectWords, type Line } from './values'
import { useWorkspace } from '../workspace/state'
import '../styles/motion.css'

/** Eight curve colours (motion.css), by the value: X is the same colour on every clip. */
const COLOURS = 8
const WHEEL = /^color\.(lift|gamma|gain)[RGB]$/
const closeGraph = (): void => useWorkspace.getState().setUnder(null)
const colourOf = (lines: readonly Line[], id: string): number => Math.max(0, lines.findIndex((l) => l.id === id)) % COLOURS

export function GraphPanel() {
  const m = useT()
  const project = useStudio((s) => s.project)
  const sequences = useStudio((s) => s.sequences)
  const currentSequence = useStudio((s) => s.currentSequence)
  const selected = useStudio((s) => s.selection[0])
  const found = useMemo(() => keyedItem({ project, sequences, currentSequence, selection: selected === undefined ? [] : [selected] }), [project, sequences, currentSequence, selected])
  const parts = found && partsOf(found.item, found.asset)
  if (!project || !found || !parts || !(parts.picture || parts.sound))
    return (
      <div className="gr-panel gr-none">
        <EmptyState icon="sliders" text={m.graph.empty} />
        <button type="button" className="tl-tool gr-close" aria-label={m.graph.close} title={m.graph.close} onClick={closeGraph}>
          <Icon d="M7 7l10 10M17 7L7 17" />
        </button>
      </div>
    )
  return <Graph key={found.item.id} found={found} fps={project.fps} />
}

function Graph({ found, fps }: { found: Found; fps: number }) {
  const m = useT()
  const { item } = found
  const lang = useStudio((s) => s.lang)
  const held = useStudio(agentBusy)
  const { cards } = useEffectCatalog()
  const all = useMemo(() => {
    const words: EffectWords = (path) => {
      const c = cards?.get(path)
      return c ? { ...effectWords(c, lang), specs: c.settings ?? [] } : null
    }
    const parts = partsOf(item, found.asset)
    return parts ? linesOf(item, parts, m, words) : []
  }, [item, found.asset, m, cards, lang])

  // Which show: those chosen in the list, or all; the one in use comes first and is drawn on top.
  const [alone, setAlone] = useState<readonly string[] | null>(null)
  const [wanted, use] = useState<string | null>(null)
  const { keyed, chosen, active, lines } = useMemo(() => {
    const keyed = all.filter((l) => isKeyed(l.keyed))
    const some = alone ? keyed.filter((l) => alone.includes(l.id)) : keyed
    const chosen = some.length ? some : keyed
    const active = chosen.find((l) => l.id === wanted) ?? chosen[0]
    return { keyed, chosen, active, lines: active ? [active, ...chosen.filter((l) => l !== active)] : [] }
  }, [all, alone, wanted])

  const g = useGraph()
  const picked = useMemo(() => picksOf(g, item.id, chosen), [g, item.id, chosen])

  // The time axis is the timeline's; the height is the panel's own.
  const tv = useShownView((s) => s.tv)
  const box = useRef<HTMLDivElement>(null)
  const [size, setSize] = useState({ w: 800, h: 160 })
  useLayoutEffect(() => {
    const el = box.current
    if (!el) return
    const measure = () => {
      const [w, h] = [el.clientWidth, el.clientHeight]
      if (w && h) setSize((s) => (s.w === w && s.h === h ? s : { w, h }))
    }
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const ro = new ResizeObserver(measure)
    ro.observe(el)
    return () => ro.disconnect()
  }, [])
  const view = tv?.view ?? { startFrame: 0, framesPerPx: 1, scrollY: 0 }
  // The panel takes room from the tracks: the clip it shows stays in sight, its keys with it.
  const timelineH = tv?.size.h ?? 0
  useEffect(() => {
    const shown = useShownView.getState().tv
    const row = shown && rowOfTrack(shown.rows, found.seq.tracks.findIndex((t) => t.items.some((i) => i.id === item.id)))
    if (!row) return
    const room = timelineH - RULER_H
    shown.setView((v) => ({ ...v, scrollY: Math.min(row.top, Math.max(v.scrollY, row.top + row.height - room)) }))
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [item.id, timelineH])

  // The scales stay as they are while keys move about inside them; they are fitted when other values show, when something
  // left them (unless the user set them), and when asked.
  const [spans, setSpans] = useState<{ for: string; own: boolean; at: Spans }>({ for: '', own: false, at: {} })
  const fitted = useMemo(() => fitSpans(chosen), [chosen])
  const what = chosen.map((l) => l.id).join()
  let at = spans.at
  if (spans.for !== what) at = fitted
  else if (!spans.own) {
    const past = Object.keys(fitted).filter((k) => !at[k] || fitted[k]!.lo < at[k]!.lo - 1e-9 || fitted[k]!.hi > at[k]!.hi + 1e-9)
    if (past.length) at = { ...at, ...Object.fromEntries(past.map((k) => [k, fitted[k]!])) }
  }
  if (at !== spans.at || spans.for !== what) setSpans({ for: what, own: false, at })
  const plot: Plot = { view, w: size.w, h: size.h, spans: at }
  const ownSpans = (next: Spans) => setSpans({ for: what, own: true, at: next })
  /** The scales, and the clip across the width. */
  const fit = () => {
    setSpans({ for: what, own: false, at: fitted })
    tv?.setView((v) => {
      const fpp = Math.max(1 / 8, (itemEnd(item) - item.start) / Math.max(1, size.w * 0.92))
      return { ...v, framesPerPx: fpp, startFrame: Math.max(0, item.start - size.w * 0.04 * fpp) }
    })
  }

  const pointer = usePlot({ found, lines, plot, picked, markers: found.seq.markers, use, setSpans: ownSpans, setView: (n) => tv?.setView(n) })
  const { plan } = pointer.drag
  const shown = useMemo(() => (plan ? lines.map((l) => (plan.changes.has(l.id) ? { ...l, keyed: plan.changes.get(l.id)! } : l)) : lines), [plan, lines])
  const shownPicks: Picked = plan ? plan.picked : picked

  // Ctrl+wheel zooms the time, Alt+wheel the values; a plain wheel scrolls the values, Shift or a sideways swipe the time.
  const wheel = useRef<(e: WheelEvent) => void>(() => {})
  wheel.current = (e) => {
    e.preventDefault()
    const r = box.current!.getBoundingClientRect()
    const every = (f: (s: Span) => Span) => ownSpans(Object.fromEntries(Object.entries(at).map(([k, s]) => [k, f(s)])))
    const zoom = wheelZoom(e)
    if (zoom !== null) tv?.setView((v) => zoomView(v, zoom, e.clientX - r.left, fps, size.w))
    else if (e.altKey) every((s) => zoomed(s, size.h, Math.exp(-e.deltaY * 0.002), e.clientY - r.top))
    else {
      const { x, y } = wheelMove(e)
      if (x) tv?.setView((v) => ({ ...v, startFrame: v.startFrame + x * v.framesPerPx }))
      else if (y) every((s) => scrolled(s, size.h, y * 0.5))
    }
  }
  useEffect(() => {
    const el = box.current
    const on = (e: WheelEvent) => wheel.current(e)
    el?.addEventListener('wheel', on, { passive: false })
    return () => el?.removeEventListener('wheel', on)
  }, [])

  const root = useRef<HTMLDivElement>(null)
  const edit = (p: Planned) => void applyKeys(found, p)
  const nudge = (p: Planned) => void applyKeys(found, p, true)
  const [menu, setMenu] = useState<{ at: MenuAt; items: MenuItem[]; label: string } | null>(null)

  /** ‹ and ›: the playhead to the nearest key before or after it, that key picked. */
  const step = (dir: -1 | 1) => {
    const s = useStudio.getState()
    const beside = lines.flatMap((l) =>
      keysOf(l).flatMap((k) => {
        const t = l.at(k.f)
        return t !== null && t >= item.start && t < itemEnd(item) && (t - s.playhead) * dir > 0 ? [{ id: l.id, f: k.f, t }] : []
      }),
    )
    if (!beside.length) return
    const t = beside.reduce((a, b) => ((b.t - a.t) * dir < 0 ? b : a)).t
    const picks: Record<string, number[]> = {}
    for (const k of beside) if (k.t === t) (picks[k.id] ??= []).push(k.f)
    pickKeys(item.id, picks)
    s.setPlayhead(t)
  }
  const selectAll = () => pickKeys(item.id, Object.fromEntries(lines.map((l) => [l.id, keysOf(l).map((k) => k.f)])))
  const remove = () => {
    if (pickedCount(picked)) edit(deleteKeys(lines, picked))
  }
  /** A key at the playhead for a value that has none yet: it starts to move. */
  const animate = (l: Line) => {
    const { playhead } = useStudio.getState()
    setAlone((a) => a && [...a, l.id])
    use(l.id)
    edit(addKey(l, Math.min(itemEnd(item) - 1, Math.max(item.start, playhead))))
  }

  const openMenu = (at: MenuAt) => {
    // The press before a right-click may just have picked another key: read what is picked now.
    const picks = picksOf(useGraph.getState(), item.id, lines)
    const now = curveShown(lines, picks, (l) => l.key(useStudio.getState().playhead))
    setMenu({
      at,
      label: m.graph.menu,
      items: [
        { id: 'copy', label: m.commands.copyKeys, disabled: !lines.length, run: () => void copyKeysNow() },
        { id: 'paste', label: m.commands.pasteKeys, disabled: held || !useGraph.getState().clipboard, run: pasteKeysNow },
        { id: 'all', label: m.graph.selectAll, disabled: !lines.length, run: selectAll },
        ...CURVES.map((c, i): MenuItem => ({ id: c, label: m.graph.curve[c], checked: now === c, disabled: held || now === null, run: () => curveNow(found, lines, picks, c), ...(i === 0 ? { separatorBefore: true, heading: m.graph.curves } : {}) })),
        { id: 'delete', label: m.graph.delete, danger: true, separatorBefore: true, disabled: held || !pickedCount(picks), run: () => edit(deleteKeys(lines, picks)) },
      ],
    })
  }
  const openAdd = (el: HTMLElement) => {
    const groups: [string, (l: Line) => boolean][] = [
      [m.properties.position, (l) => l.id.startsWith('transform.') && !l.id.includes('crop')],
      [m.properties.colour, (l) => l.id.startsWith('color.') && !WHEEL.test(l.id)],
      [m.colour.wheels, (l) => WHEEL.test(l.id)],
      [m.properties.crop, (l) => l.id.startsWith('transform.crop')],
      [m.properties.sound, (l) => l.id === 'volumeDb'],
      [m.properties.speedSection, (l) => l.id === 'speed'],
      [m.effects.title, (l) => l.id.startsWith('fx.')],
    ]
    const items = groups.flatMap(([heading, is]) => all.filter((l) => is(l) && !isKeyed(l.keyed)).map((l, i): MenuItem => ({ id: l.id, label: l.label, run: () => animate(l), ...(i === 0 ? { heading, separatorBefore: true } : {}) })))
    setMenu({ at: menuAtAnchor(el), label: m.graph.add, items })
  }

  // With the focus here the editing keys are the graph's, whatever is picked: Delete never takes the clip away.
  const onKeyDown = (e: React.KeyboardEvent) => {
    if ((e.target as HTMLElement).tagName === 'INPUT') return
    const mod = e.ctrlKey || e.metaKey
    const k = e.key.toLowerCase()
    const some = pickedCount(picked) > 0
    const mine: Record<string, () => void> = mod
      ? e.altKey
        ? {}
        : { c: () => void (some && copyKeysNow()), x: () => void (some && copyKeysNow() && remove()), v: pasteKeysNow, a: selectAll, d: () => {} }
      : {
          delete: remove,
          backspace: remove,
          ...(some ? { escape: () => pickKeys(item.id, {}) } : {}),
          ...(some && !held
            ? {
                arrowleft: () => nudge(moveKeys(lines, picked, e.shiftKey ? -10 : -1)),
                arrowright: () => nudge(moveKeys(lines, picked, e.shiftKey ? 10 : 1)),
                arrowup: () => nudge(moveKeys(lines, picked, 0, (l) => ((e.shiftKey ? 10 : 1) * l.step) / l.factor)),
                arrowdown: () => nudge(moveKeys(lines, picked, 0, (l) => (-(e.shiftKey ? 10 : 1) * l.step) / l.factor)),
              }
            : {}),
        }
    const run = isMenuKey(e) ? () => openMenu(menuAtElement(box.current!)) : mine[k]
    if (!run) return
    e.preventDefault()
    run()
  }

  /** A row of the list clicked: that value alone, and once more all of them again; with Ctrl or Shift it joins or goes. */
  const choose = (l: Line, more: boolean) => {
    if (!more) {
      setAlone(alone?.length === 1 && alone[0] === l.id ? null : [l.id])
      return use(l.id)
    }
    const ids = chosen.map((x) => x.id)
    if (!ids.includes(l.id)) {
      setAlone([...ids, l.id])
      use(l.id)
    } else if (ids.length > 1) setAlone(ids.filter((x) => x !== l.id))
  }

  return (
    <div ref={root} className="gr-panel" data-testid="graph" tabIndex={0} aria-label={m.graph.title} onKeyDown={onKeyDown}>
      <div className="gr-bar" role="toolbar" aria-label={m.graph.title}>
        <div className="gr-title">
          <Icon d={GRAPH_ICON} />
          <span>{m.graph.title}</span>
        </div>
        <Steps lines={lines} item={item} held={held} step={step} edit={edit} />
        <CurveButtons lines={lines} picked={picked} held={held} choose={(c: Curve) => curveNow(found, lines, picked, c)} />
        {active && (
          <Readings
            key={active.id}
            line={shown[0] ?? active}
            picks={shownPicks[active.id]}
            fps={fps}
            held={held}
            within={(t) => t >= item.start && t < itemEnd(item)}
            put={(v, t) => edit(t === null ? setValue([active], picked, v) : addKey(active, t, v))}
          />
        )}
        <div className="gr-end">
          <button type="button" className="tl-tool" aria-label={m.graph.fit} title={m.graph.fit} disabled={!lines.length} onClick={fit}>
            <Icon d="M4 9V5h4M20 9V5h-4M4 15v4h4M20 15v4h-4M7 14c5 0 5-4 10-4" />
          </button>
          <button type="button" className="tl-tool" aria-label={m.graph.close} title={m.graph.close} onClick={closeGraph}>
            <Icon d="M7 7l10 10M17 7L7 17" />
          </button>
        </div>
      </div>
      <div className="gr-list">
        {keyed.length > 0 && (
          <ul aria-label={m.graph.values}>
            {keyed.map((l) => (
              <Row key={l.id} line={shown.find((x) => x.id === l.id) ?? l} colour={colourOf(all, l.id)} on={chosen.includes(l)} active={l === active} choose={(more) => choose(l, more)} />
            ))}
          </ul>
        )}
        <button type="button" className="gr-add" disabled={held} onClick={(e) => openAdd(e.currentTarget)}>
          <Icon d="M12 5v14M5 12h14" />
          {m.graph.add}
        </button>
      </div>
      <div ref={box} className="gr-plot">
        <svg
          ref={pointer.el}
          width={size.w}
          height={size.h}
          role="img"
          aria-label={m.graph.plot}
          data-testid="graph-plot"
          {...pointer.handlers}
          onContextMenu={(e) => {
            e.preventDefault()
            openMenu({ x: e.clientX, y: e.clientY, back: root.current })
          }}
        >
          <Ground plot={plot} item={item} active={active} />
          {[...shown].reverse().map((l) => (
            <g key={l.id} className={`gr-line gr-c${colourOf(all, l.id)}${l.id === active?.id ? ' on' : ''}`}>
              <path className="gr-curve" d={curvePath(plot, l)} />
              {grips(plot, l, shownPicks).map((h) => (
                <g key={`${h.f}${h.side}`} className="gr-handle">
                  <line x1={h.x0} y1={h.y0} x2={h.x} y2={h.y} />
                  <circle cx={h.x} cy={h.y} r={3.5} />
                </g>
              ))}
              {dots(plot, l).map((d) => (
                <path key={d.f} className={isPicked(shownPicks, l.id, d.f) ? 'gr-key picked' : 'gr-key'} data-key={`${l.id}@${d.f}`} d={`M${d.x} ${d.y - 5.5}l5.5 5.5-5.5 5.5-5.5-5.5z`} />
              ))}
            </g>
          ))}
          {pointer.drag.box && <rect className="gr-box" x={pointer.drag.box.x} y={pointer.drag.box.y} width={pointer.drag.box.w} height={pointer.drag.box.h} />}
        </svg>
        <PlayLine plot={plot} />
        {!keyed.length && <p className="gr-hint">{m.graph.noKeys}</p>}
        {pointer.drag.hand && <Tag hand={pointer.drag.hand} lines={shown} start={item.start} fps={fps} width={size.w} height={size.h} />}
      </div>
      <Leave>{menu && <ContextMenu at={menu.at} label={menu.label} items={menu.items} onClose={() => setMenu(null)} />}</Leave>
    </div>
  )
}

/** The lines of the scale with their numbers, and the clip's own time lighter than what is beside it. */
function Ground({ plot, item, active }: { plot: Plot; item: Found['item']; active: Line | undefined }) {
  const m = useT()
  const [a, b] = [Math.max(0, xOf(plot.view, item.start)), Math.min(plot.w, xOf(plot.view, itemEnd(item)))]
  const s = active && spanOf(plot, active)
  return (
    <>
      {b > a && <rect className="gr-clip" x={a} y={0} width={b - a} height={plot.h} />}
      {s &&
        ticks(s, plot.h).map((t) => (
          <g key={t.v} className={t.v === 0 ? 'gr-tick zero' : 'gr-tick'}>
            <line x1={0} x2={plot.w} y1={Math.round(t.y) + 0.5} y2={Math.round(t.y) + 0.5} />
            <text x={6} y={Math.round(t.y) - 4}>
              {t.v.toFixed(t.decimals)}
              {active.unit === 'none' ? '' : m.properties.unit[active.unit]}
            </text>
          </g>
        ))}
    </>
  )
}

function PlayLine({ plot }: { plot: Plot }) {
  const at = useStudio((s) => s.playhead)
  const x = xOf(plot.view, at)
  return x < 0 || x > plot.w ? null : <div className="gr-playhead" style={{ transform: `translateX(${Math.round(x)}px)` }} />
}

/** A value of the list: its colour, name and what it is at the playhead. */
function Row({ line, colour, on, active, choose }: { line: Line; colour: number; on: boolean; active: boolean; choose(more: boolean): void }) {
  const m = useT()
  const value = useStudio((s) => written(valueAt(line.keyed, line.key(s.playhead)) * line.factor, line.step))
  return (
    <li>
      <button type="button" className={`gr-row gr-c${colour}${on ? ' shown' : ''}${active ? ' on' : ''}`} aria-pressed={on} aria-label={m.graph.show(line.label)} title={line.label} data-line={line.id} onClick={(e) => choose(e.ctrlKey || e.metaKey || e.shiftKey)}>
        <i aria-hidden="true" />
        <span>{line.label}</span>
        <em>
          {value}
          {line.unit === 'none' ? '' : m.properties.unit[line.unit]}
        </em>
      </button>
    </li>
  )
}

/** Beside the pointer while a key or a handle is dragged: when, how much, how fast. */
function Tag({ hand, lines, start, fps, width, height }: { hand: InHand; lines: readonly Line[]; start: number; fps: number; width: number; height: number }) {
  const m = useT()
  const l = lines.find((x) => x.id === hand.line)
  const t = l?.at(hand.f)
  if (!l || t === null || t === undefined) return null
  const unit = l.unit === 'none' ? '' : m.properties.unit[l.unit]
  const top = Math.min(height - 26, Math.max(4, hand.y - 28))
  return (
    <div className="gr-tag" style={hand.x > width - 190 ? { top, right: width - hand.x + 12 } : { top, left: hand.x + 14 }}>
      {`${shortTime(t - start, fps)} · ${written(valueAt(l.keyed, hand.f) * l.factor, l.step)}${unit} · ${written(pace(l, t, fps), l.step)}${unit}${m.effects.unit.perSecond}`}
    </div>
  )
}
