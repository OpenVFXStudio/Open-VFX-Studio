// A subtitle file from before Unicode: how its letters are read is a guess, so the first lines are shown before they are
// added, and another way can be chosen.
import { useEffect, useRef, useState } from 'react'
import { plainError } from '../errors'
import { useT } from '../i18n'
import { useStudio } from '../store'
import { Backdrop } from '../ui/Backdrop'
import { Leave } from '../ui/Leave'
import { OLD_LETTERS, readSubtitles, useAsked, type Asked, type OldLetters } from './files'
import '../styles/subtitles.css'

export function ReadAsDialog() {
  const asked = useAsked((s) => s.asked)
  return <Leave>{asked && <Ask key={asked.path} asked={asked} />}</Leave>
}

function Ask({ asked }: { asked: Asked }) {
  const m = useT()
  const w = m.subtitles
  const [as, setAs] = useState(asked.seen.encoding as OldLetters)
  const [first, setFirst] = useState<string[] | null>(asked.seen.first)
  const add = useRef<HTMLButtonElement>(null)
  useEffect(() => {
    const back = document.activeElement as HTMLElement | null
    add.current?.focus()
    return () => back?.focus?.()
  }, [])
  // Only the last choice's answer counts.
  const turn = useRef(0)
  const change = async (to: OldLetters) => {
    const mine = ++turn.current
    setAs(to)
    setFirst(null)
    try {
      const seen = await readSubtitles(asked.path, to)
      if (mine === turn.current) setFirst(seen.first)
    } catch (err) {
      if (mine === turn.current) useStudio.getState().showToast(plainError(err, m))
    }
  }
  return (
    <Backdrop onClose={() => asked.answer(null)}>
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby="read-as-title"
        className="dialog read-as"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key !== 'Escape') return
          e.stopPropagation()
          asked.answer(null)
        }}
      >
        <h2 id="read-as-title">{asked.seen.name}</h2>
        <div className="dialog-body scroll-area">
          <p className="hint">{w.old}</p>
          <label className="read-as-row">
            <span>{w.readAs}</span>
            <select value={as} onChange={(e) => void change(e.target.value as OldLetters)}>
              {OLD_LETTERS.map((k) => (
                <option key={k} value={k}>
                  {w.letters[k]}
                </option>
              ))}
            </select>
          </label>
          <ul className="read-as-lines" aria-live="polite">
            {(first ?? []).map((l, i) => (
              <li key={i}>{l}</li>
            ))}
          </ul>
        </div>
        <div className="confirm-actions">
          <button type="button" onClick={() => asked.answer(null)}>
            {m.conversations.cancel}
          </button>
          <button ref={add} type="button" className="primary" disabled={!first} onClick={() => asked.answer(as)}>
            {w.add}
          </button>
        </div>
      </div>
    </Backdrop>
  )
}
