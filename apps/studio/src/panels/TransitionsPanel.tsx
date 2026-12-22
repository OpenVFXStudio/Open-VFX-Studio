// The library's Transitions section: a tile for each kind, playing under the pointer (or with the focus on it). Drag one
// onto a cut in the timeline, or press its + for the chosen cuts, or else the cut nearest the playhead. A right-click
// makes it the default, which Ctrl+T puts in. The tiles are drawn by the same rules as the picture (`cutLook`).
import { useEffect, useRef, useState } from 'react'
import { TRANSITION_KINDS, type TransitionKind } from '@ovs/project'
import { cutLook, type CutLook } from '@ovs/project/cuts'
import { useT } from '../i18n'
import { sideStyle } from '../preview/CutStage'
import { agentBusy, useStudio } from '../store'
import { sequenceShown } from '../timeline/act'
import { shortcutOf } from '../timeline/commands'
import { defaultCut, jointsMeant, putCut, setDefaultCut, type CutChoice } from '../timeline/cuts'
import { ContextMenu, isMenuKey, menuAtElement, type MenuAt } from '../ui/ContextMenu'
import { Leave } from '../ui/Leave'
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
  const look: CutLook = cutLook(kind, undefined, p)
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

export function TransitionsPanel() {
  const m = useT()
  const held = useStudio(agentBusy)
  // The cuts a + means now; what is chosen changes far less often than the playhead, so only their number is read.
  const count = useStudio((s) => {
    const seq = sequenceShown(s)
    return seq && (s.cuts.length || s.selection.length) ? jointsMeant(seq, s).length : 1
  })
  const [playing, setPlaying] = useState<string | null>(null)
  const [menu, setMenu] = useState<{ kind: TransitionKind; at: MenuAt } | null>(null)
  const [usual, setUsual] = useState(() => defaultCut().kind)
  const drag = useRef(false)
  const choice = (kind: string): CutChoice => (defaultCut().kind === kind ? defaultCut() : { kind })
  const key = shortcutOf('transition')
  return (
    <div className="cut-library">
      <p className="cut-hint">{m.cuts.hint}</p>
      <ul className="cut-tiles">
        {TRANSITION_KINDS.map((kind) => (
          <li
            key={kind}
            className="cut-tile"
            tabIndex={0}
            aria-label={`${m.cuts.kinds[kind]}. ${m.cuts.about[kind]}`}
            title={m.cuts.about[kind]}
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
              {m.cuts.kinds[kind]}
              {usual === kind && <span className="cut-usual" title={key}>{m.cuts.isDefault}</span>}
            </span>
            <button type="button" className="cut-add" tabIndex={-1} disabled={held} aria-label={`${m.cuts.add(m.cuts.kinds[kind])}. ${m.cuts.addTo(Math.max(1, count))}`} title={m.cuts.addTo(Math.max(1, count))} onDoubleClick={(e) => e.stopPropagation()} onClick={() => putCut(choice(kind))}>
              <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M6 2v8M2 6h8" /></svg>
            </button>
          </li>
        ))}
      </ul>
      <Leave>
        {menu && (
          <ContextMenu
            at={menu.at}
            label={m.cuts.kinds[menu.kind]}
            items={[
              { id: 'add', label: m.cuts.addTo(Math.max(1, count)), disabled: held, run: () => void putCut(choice(menu.kind)) },
              {
                id: 'default',
                label: m.cuts.asDefault,
                checked: usual === menu.kind,
                toggles: true,
                separatorBefore: true,
                run: () => {
                  setDefaultCut({ kind: menu.kind })
                  setUsual(menu.kind)
                },
              },
            ]}
            onClose={() => setMenu(null)}
          />
        )}
      </Leave>
    </div>
  )
}
