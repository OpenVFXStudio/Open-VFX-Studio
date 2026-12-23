// The library's Transitions section: a tile for each kind, playing under the pointer (or with the focus on it). Drag one
// onto a cut in the timeline, or press its + for the chosen cuts, or else the cut nearest the playhead. A right-click
// makes it the default, which Ctrl+T puts in. The tiles are drawn by the same rules as the picture (`cutLook`).
import { useEffect, useRef, useState } from 'react'
import { TRANSITION_KINDS } from '@ovs/project'
import { cutLook, isCutKind, type CutLook } from '@ovs/project/cuts'
import { effectWords } from '../cardWords'
import { useT } from '../i18n'
import { formats } from '../i18n/format'
import { sideStyle } from '../preview/CutStage'
import { agentBusy, useStudio } from '../store'
import { sequenceShown } from '../timeline/act'
import { shortcutOf } from '../timeline/commands'
import { defaultCut, jointsMeant, putCut, setDefaultCut, type CutChoice } from '../timeline/cuts'
import { useCutPages } from '../timeline/cutPages'
import { timeCode } from '../timeline/time'
import { ContextMenu, isMenuKey, menuAtElement, type MenuAt } from '../ui/ContextMenu'
import { Leave } from '../ui/Leave'
import { MakeWithAgent } from './agent/MakeLine'
import { giveCutDrag } from './cutDrag'
import '../styles/cuts.css'

/** Where a tile stands still, and one round of its play: a moment of each picture around the transition. */
const REST = 0.4
const ROUND_MS = 1700
const PLAY_MS = 900

function progressAt(ms: number): number {
  const t = ms % ROUND_MS
  const lead = (ROUND_MS - PLAY_MS) / 2
  return Math.min(1, Math.max(0, (t - lead) / PLAY_MS))
}

/** The two pictures of a tile, put together as the preview puts together two clips. */
function Sample({ kind, playing }: { kind: string; playing: boolean }) {
  const [p, setP] = useState(REST)
  useEffect(() => {
    if (!playing || matchMedia?.('(prefers-reduced-motion: reduce)').matches) return setP(REST)
    let raf = 0
    const began = performance.now()
    const step = (now: number) => {
      setP(progressAt(now - began))
      raf = requestAnimationFrame(step)
    }
    raf = requestAnimationFrame(step)
    return () => cancelAnimationFrame(raf)
  }, [playing])
  // A page is not run here: its tile is the two pictures it goes between, the edge between them its own.
  const look: CutLook = isCutKind(kind) ? cutLook(kind, undefined, p) : { how: 'wipe', direction: 'right', edge: 0.5, soft: 0 }
  const wash = look.how === 'mix' ? look.wash : undefined
  const blur = look.how === 'strip' ? look.blur : 0
  const scale = (side: 'from' | 'to') => (look.how === 'mix' && look[side] !== 1 ? { transform: `scale(${look[side]})` } : {})
  return (
    <span className="cut-sample" aria-hidden="true">
      <span className="cut-sample-mix" style={blur ? { filter: `blur(${blur * 60}px)` } : undefined}>
        <span className="cut-side" data-side="from" style={sideStyle(look, 'from')}><span className="cut-sample-a" style={scale('from')} /></span>
        <span className="cut-side" data-side="to" style={sideStyle(look, 'to')}><span className="cut-sample-b" style={scale('to')} /></span>
      </span>
      {wash && <span className="cut-sample-wash" style={{ background: wash.color, opacity: wash.amount }} />}
    </span>
  )
}

/** The cuts a request (or a tile's +) is for now. */
function cutsMeant() {
  const s = useStudio.getState()
  const seq = sequenceShown(s)
  return seq ? jointsMeant(seq, s) : []
}

export function TransitionsPanel() {
  const m = useT()
  const held = useStudio(agentBusy)
  const lang = useStudio((s) => s.lang)
  // The cuts a + means now; what is chosen changes far less often than the playhead, so only their number is read.
  const count = useStudio((s) => {
    const seq = sequenceShown(s)
    return seq && (s.cuts.length || s.selection.length) ? jointsMeant(seq, s).length : 1
  })
  const [playing, setPlaying] = useState<string | null>(null)
  const [menu, setMenu] = useState<{ kind: string; at: MenuAt } | null>(null)
  const { pages, page, title } = useCutPages()
  const [usual, setUsual] = useState(() => defaultCut().kind)
  const drag = useRef(false)
  const choice = (kind: string): CutChoice => (defaultCut().kind === kind ? defaultCut() : { kind })
  const key = shortcutOf('transition')
  const about = (kind: string): string => {
    if (isCutKind(kind)) return m.cuts.about[kind]
    const c = page(kind)
    return (c && effectWords(c, lang).about) || title(kind)
  }
  const tile = (kind: string) => (
    <li
      key={kind}
      className="cut-tile"
      tabIndex={0}
      aria-label={`${title(kind)}. ${about(kind)}`}
      title={about(kind)}
      data-kind={kind}
      draggable={!held}
      onPointerEnter={() => setPlaying(kind)}
      onPointerLeave={() => !drag.current && setPlaying(null)}
      onFocus={() => setPlaying(kind)}
      onBlur={() => setPlaying(null)}
      onDragStart={(e) => {
        drag.current = true
        giveCutDrag(e.dataTransfer, choice(kind))
      }}
      onDragEnd={() => {
        drag.current = false
        setPlaying(null)
      }}
      onDoubleClick={() => putCut(choice(kind))}
      onKeyDown={(e) => {
        if (e.target !== e.currentTarget) return
        if (e.key === 'Enter') putCut(choice(kind))
        else if (isMenuKey(e)) setMenu({ kind, at: menuAtElement(e.currentTarget) })
        else return
        e.preventDefault()
      }}
      onContextMenu={(e) => {
        e.preventDefault()
        setMenu({ kind, at: { x: e.clientX, y: e.clientY, back: e.currentTarget } })
      }}
    >
      <Sample kind={kind} playing={playing === kind} />
      <span className="cut-tile-name">
        <span className="cut-tile-title">{title(kind)}</span>
        {usual === kind && <span className="cut-usual" title={key}>{m.cuts.isDefault}</span>}
      </span>
      <button type="button" className="cut-add" tabIndex={-1} disabled={held} aria-label={formats().sentences([m.cuts.add(title(kind)), m.cuts.addTo(Math.max(1, count))])} title={m.cuts.addTo(Math.max(1, count))} onDoubleClick={(e) => e.stopPropagation()} onClick={() => putCut(choice(kind))}>
        <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M6 2v8M2 6h8" /></svg>
      </button>
    </li>
  )
  return (
    <div className="cut-library">
      <p className="cut-hint">{m.cuts.hint}</p>
      <ul className="cut-tiles">
        {TRANSITION_KINDS.map(tile)}
      </ul>
      {pages.length > 0 && <h4 className="cut-head">{m.cuts.pages}</h4>}
      {pages.length > 0 && <ul className="cut-tiles">{pages.map((p) => tile(p.use))}</ul>}
      <MakeWithAgent
        name={m.cuts.describe}
        label={m.cuts.describeHint}
        example={m.cuts.example}
        disabled={held}
        ready={() => {
          const there = cutsMeant().length > 0
          if (!there) useStudio.getState().showToast(m.cuts.noCut)
          return there
        }}
        request={(what) => {
          const on = cutsMeant()
          const fps = useStudio.getState().project?.fps ?? 30
          const at = on[0]?.at ?? useStudio.getState().playhead
          const times = formats().list([...new Set((on.length ? on.map((j) => j.at) : [at]).map((x) => timeCode(x, fps)))])
          return { at, itemIds: [...new Set(on.flatMap((j) => [j.from.id, j.to.id]))], text: m.cuts.describeDraft(times) + what }
        }}
      />
      <Leave>
        {menu && (
          <ContextMenu
            at={menu.at}
            label={title(menu.kind)}
            items={[
              { id: 'add', label: m.cuts.addTo(Math.max(1, count)), disabled: held, run: () => void putCut(choice(menu.kind)) },
              // A page belongs to this project: the default is used in every one.
              ...(!isCutKind(menu.kind) ? [] : [{
                id: 'default',
                label: m.cuts.asDefault,
                checked: usual === menu.kind,
                toggles: true as const,
                separatorBefore: true,
                run: () => {
                  setDefaultCut({ kind: menu.kind })
                  setUsual(menu.kind)
                },
              }]),
            ]}
            onClose={() => setMenu(null)}
          />
        )}
      </Leave>
    </div>
  )
}
