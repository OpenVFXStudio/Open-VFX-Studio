// Closing OVS while work runs (spec: closing and notifications): the question, asked by the shell (apps/desktop/src/
// closing.ts) whichever way OVS is closed, and the strip while it waits for the work to end. The shell decides; this
// shows what it says and sends the answer.
import { useEffect, useRef, useState } from 'react'
import { closingBridge, type CloseAnswer, type ClosePiece, type CloseView } from '../desktop'
import { useT, type Messages } from '../i18n'
import { formats } from '../i18n/format'
import { Leave, useFocusBack } from '../ui/Leave'
import { NoticeCard } from '../ui/NoticeCard'
import { jobLine } from './JobsPanel'
import { Backdrop } from '../ui/Backdrop'
import '../styles/alerts.css'

const IDLE: CloseView = { kind: 'idle' }

/** What the shell says about closing. */
function useClosing(): CloseView {
  const [view, setView] = useState<CloseView>(() => closingBridge()?.get() ?? IDLE)
  useEffect(() => closingBridge()?.onState(setView), [])
  return view
}
const answer = (a: CloseAnswer) => closingBridge()?.answer(a)

export function ClosingAsk() {
  const view = useClosing()
  // The question is on the page: without this the shell asks with a dialog of its own after 2 s.
  useEffect(() => {
    if (view.kind === 'asking') answer('seen')
  }, [view])
  return <Leave>{view.kind === 'asking' && <Ask why={view.why} pieces={view.pieces} />}</Leave>
}

/** Closing throws away what this work has made so far (the shell's own: apps/desktop/src/closing.ts, loses). */
const loses = (p: ClosePiece): boolean => p.fate === 'lost' || p.fate === 'startsOver' || p.fate === 'restNotMade'
/** At most this many lines, what closing loses first; then how many more. */
const MOST = 3
const nameOf = (p: ClosePiece, m: Messages): string =>
  p.name ?? (p.kind === 'save' ? m.saves.unsaved : p.kind === 'agent' ? p.label : jobLine({ id: p.id, kind: p.kind, label: p.label, state: 'running', progress: p.progress, etaSec: p.etaSec, error: null, result: null, log: [] }, m))
const howFar = (p: ClosePiece, m: Messages): string => (p.kind === 'save' ? '' : p.waiting ? m.closing.waiting : p.kind === 'agent' ? m.closing.working : formats().percent(p.progress * 100))

function Ask({ why, pieces }: { why: 'close' | 'update'; pieces: ClosePiece[] }) {
  const m = useT()
  const c = m.closing
  const box = useRef<HTMLDivElement>(null)
  const keep = useRef<HTMLButtonElement>(null)
  useFocusBack(box, () => keep.current)
  const done = pieces.length === 0
  const title = done ? c.done : c.ask[why]
  const shown = [...pieces].sort((a, b) => Number(loses(b)) - Number(loses(a))).slice(0, MOST)
  return (
    <Backdrop onClose={() => answer('keep')}>
      <div
        ref={box}
        role="dialog"
        aria-modal="true"
        aria-label={title}
        className="dialog closing-ask"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key !== 'Escape') return
          e.stopPropagation()
          answer('keep')
        }}
      >
        <h2>{title}</h2>
        {!done && (
          <ul>
            {shown.map((p) => (
              <li key={p.id}>
                <span className="closing-name" title={nameOf(p, m)}>
                  {nameOf(p, m)}
                </span>
                {loses(p) && <span className="closing-lost">{c.lost[why]}</span>}
                {howFar(p, m) && <span className="closing-far">{howFar(p, m)}</span>}
              </li>
            ))}
          </ul>
        )}
        {pieces.length > MOST && <p className="closing-more">{c.more(pieces.length - MOST)}</p>}
        <div className="confirm-actions">
          <button type="button" className={pieces.some(loses) ? 'danger' : undefined} onClick={() => answer('now')}>
            {done ? c.go[why] : c.now[why]}
          </button>
          {!done && (
            <button type="button" onClick={() => answer('whenDone')}>
              {c.whenDone[why]}
            </button>
          )}
          <button ref={keep} type="button" className="primary" onClick={() => answer('keep')}>
            {done ? c.keepOpen : c.keep}
          </button>
        </div>
      </div>
    </Backdrop>
  )
}

/** While OVS waits to close: a slim line of its own under the title bar. It may be there for hours, so unlike the notices
 *  it covers nothing. */
export function ClosingStrip() {
  const c = useT().closing
  const view = useClosing()
  if (view.kind !== 'waiting') return null
  return (
    <section role="region" aria-label={c.region} className="closing-strip">
      <p>{c.strip[view.why]}</p>
      <button type="button" onClick={() => answer('open')}>
        {c.keepOpen}
      </button>
    </section>
  )
}

/** Among the notices: OVS was to close when the work was done, and why it did not. */
export function ClosingNotice() {
  const m = useT()
  const c = m.closing
  const view = useClosing()
  return (
    <Leave>
      {view.kind === 'stayed' ? (
        <NoticeCard
          label={c.region}
          tone="error"
          text={view.failed.length ? c.stayed(formats().list(view.failed.map((f) => f.name ?? f.label))) : c.stayedCore}
          actions={
            <>
              <button type="button" onClick={() => answer('now')}>
                {c.go[view.why]}
              </button>
              <button type="button" onClick={() => answer('open')}>
                {c.dismiss}
              </button>
            </>
          }
        />
      ) : null}
    </Leave>
  )
}
