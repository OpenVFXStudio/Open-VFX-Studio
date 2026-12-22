// Finding a file that moved: what is different about the one picked, and the other missing files found with it. Asked
// only when there is something to say; a file that is just the same goes in at once (mediaLibrary.ts).
import { useEffect, useRef, useState, type FormEvent } from 'react'
import { createPortal } from 'react-dom'
import { useT } from '../i18n'
import { applyRelink, lookAt, useLibrary, type Difference, type Found, type Relink } from '../mediaLibrary'
import { clock } from '../media'
import { useStudio } from '../store'
import { Leave } from '../ui/Leave'
import { Backdrop } from '../ui/Backdrop'

export function RelinkDialog() {
  const relink = useLibrary((s) => s.relink)
  // Over the whole window, not inside the panel it is asked from.
  return createPortal(<Leave>{relink && <Ask key={'ask' in relink ? 'ask' : 'found'} relink={relink} />}</Leave>, document.body)
}

function Ask({ relink }: { relink: Relink }) {
  const m = useT()
  const w = m.media
  const fps = useStudio((s) => s.project?.fps ?? 30)
  const [withOthers, setWithOthers] = useState(true)
  const [typed, setTyped] = useState('')
  const field = useRef<HTMLInputElement>(null)
  const cancel = useRef<HTMLButtonElement>(null)
  const back = useRef<Element | null>(null)
  useEffect(() => {
    back.current = document.activeElement
    ;(field.current ?? cancel.current)?.focus()
  }, [])
  const close = () => {
    useLibrary.setState({ relink: null })
    ;(back.current as HTMLElement | null)?.focus?.()
  }
  const said = (d: Difference): string => {
    switch (d.code) {
      case 'length':
        return w.differs.length(clock(d.was, fps), clock(d.now, fps))
      case 'short':
        return w.differs.short(d.clips)
      case 'size':
        return w.differs.size(d.was.join('×'), d.now.join('×'))
      case 'sound':
        return d.now ? w.differs.sound : w.differs.noSound
    }
  }
  const differs = (f: Found) => (
    <ul className="relink-differs">
      {f.differs.map((d) => (
        <li key={d.code}>{said(d)}</li>
      ))}
    </ul>
  )
  const asking = 'ask' in relink
  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (asking) {
      const path = typed.trim().replace(/^"(.*)"$/, '$1')
      if (path) void lookAt(relink, path)
    } else void applyRelink(relink.asset, relink.path, withOthers && relink.others.length > 0)
  }
  const title = relink.missing ? w.findTitle : w.replaceTitle
  return (
    <Backdrop onClose={close}>
      <form
        role="dialog"
        aria-modal="true"
        aria-label={title}
        className="dialog relink"
        onSubmit={submit}
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          // The keys stay here: the list behind it has Delete and the arrows.
          e.stopPropagation()
          if (e.key === 'Escape') close()
        }}
      >
        <div className="dialog-body scroll-area">
          <h2>{title}</h2>
          {asking ? (
            <label className="relink-where">
              {w.whereIs(relink.name)}
              <input ref={field} value={typed} onChange={(e) => setTyped(e.target.value)} />
            </label>
          ) : (
            <>
              <p className="relink-file">
                <b>{relink.name}</b>
                <span title={relink.path}>{relink.path}</span>
              </p>
              {relink.found.differs.length > 0 && (
                <div className="relink-warn">
                  <p>{w.notTheSame}</p>
                  {differs(relink.found)}
                </div>
              )}
              {relink.others.length > 0 && (
                <>
                  <label className="relink-check">
                    <input type="checkbox" checked={withOthers} onChange={(e) => setWithOthers(e.target.checked)} />
                    {w.othersToo(relink.others.length)}
                  </label>
                  <ul className="relink-others">
                    {relink.others.map((o) => (
                      <li key={o.asset}>
                        <span title={o.path}>{o.name}</span>
                        {o.differs.length > 0 && differs(o)}
                      </li>
                    ))}
                  </ul>
                </>
              )}
            </>
          )}
        </div>
        <div className="confirm-actions">
          <button type="button" ref={cancel} onClick={close}>
            {m.actions.cancel}
          </button>
          <button type="submit" className="primary" disabled={asking && !typed.trim()}>
            {asking ? w.next : w.use}
          </button>
        </div>
      </form>
    </Backdrop>
  )
}
