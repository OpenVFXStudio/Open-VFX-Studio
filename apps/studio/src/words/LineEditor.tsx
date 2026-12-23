// The caption line being edited, in place of its row: its words, its times, and what is done to it.
import { useEffect, useRef, useState } from 'react'
import { newId, type Plan, type Sequence } from '@ovs/project'
import { t, useT } from '../i18n'
import { useStudio } from '../store'
import { applyPlan, note } from '../timeline/act'
import type { EditName } from '../timeline/editNames'
import { edit, lineNow, sequenceNow } from './edit'
import { Icon } from './Icon'
import { joinLine, lineTime, nextLine, parseTime, retime, setText, splitLine, type Line } from './lines'
import { useWordsKept } from './waiting'
import { withKey } from '../timeline/commands'

type Props = {
  line: Line
  top: number
  fps: number
  held: boolean
  tag: string | null
  /** Enter goes on to the next line (`on`), Escape back to the list. */
  onDone(on: boolean): void
  onRemove(el: HTMLElement): void
}

/** What was typed is kept when the focus leaves it; Escape puts the words back. */
export function LineEditor({ line, top, fps, held, tag, onDone, onRemove }: Props) {
  const w = useT().words
  const box = useRef<HTMLDivElement>(null)
  const area = useRef<HTMLTextAreaElement>(null)
  const [text, setDraft] = useState(line.text)
  const draft = useRef(text)
  // The words the project has, as last seen: when they change by another hand (undo, the agent), theirs are shown.
  const saved = useRef(line.text)
  useEffect(() => {
    if (saved.current === line.text) return
    saved.current = draft.current = line.text
    setDraft(line.text)
  }, [line.text])

  /** False: an agent works, and what was typed waits here. */
  const save = (): boolean => {
    const [typed, before] = [draft.current, saved.current]
    if (typed === before) return true
    if (useStudio.getState().refusedNow()) return false
    saved.current = typed
    const done = edit((s) => {
      const l = lineNow(s, line.id)
      return l ? setText(s, l, typed) : null
    })
    // Not taken (a locked track): the line says what it says.
    if (!done) {
      saved.current = draft.current = before
      setDraft(before)
    }
    return true
  }
  useEffect(() => {
    const el = area.current
    el?.focus({ preventScroll: true })
    el?.setSelectionRange(el.value.length, el.value.length)
  }, [])
  // Left by a click on another line, or with the panel or the timeline: what was typed stays.
  useWordsKept({ item: line.id }, () => (draft.current === saved.current ? null : draft.current))

  /** Its words are saved, then the plan runs on what is there now. */
  const act = (plan: (s: Sequence, l: Line) => Plan | null, name: EditName) => {
    if (!save()) return false
    return edit((s) => {
      const l = lineNow(s, line.id)
      return l ? plan(s, l) : null
    }, name)
  }
  const split = () => {
    const at = area.current?.selectionStart ?? 0
    const right = newId('i')
    let where = true
    act((s, l) => {
      const p = splitLine(s, l, at, right)
      where = p !== null
      return p
    }, 'splitLine')
    if (!where) note(w.splitWhere)
  }
  const when = (edge: 'start' | 'end') => (frame: number) => {
    if (!save()) return
    const seq = sequenceNow()
    const l = seq && lineNow(seq, line.id)
    if (!seq || !l) return
    // A start past the end takes the line along.
    const past = edge === 'start' && frame >= l.end
    const p = retime(seq, l, edge === 'start' ? frame : l.start, past ? frame + l.end - l.start : edge === 'end' ? frame : l.end)
    const kept = p.stopped?.why === 'collision'
    applyPlan(seq, kept ? { ops: p.ops } : p, 'place')
    if (kept) note(w.timesHeld)
    // The picture shows where the line begins now.
    const now = sequenceNow()
    const moved = now && lineNow(now, line.id)
    if (edge === 'start' && moved) useStudio.getState().setPlayhead(moved.start)
  }
  const type = (v: string) => {
    draft.current = v
    setDraft(v)
  }
  return (
    <div
      ref={box}
      role="group"
      aria-label={w.lineLabel(lineTime(line.start, fps), line.text)}
      data-line={line.id}
      className="words-editor"
      style={{ transform: `translateY(${top}px)` }}
      onKeyDown={(e) => {
        if (e.key !== 'Escape' || e.defaultPrevented) return
        e.preventDefault()
        e.stopPropagation()
        draft.current = saved.current
        onDone(false)
      }}
    >
      <textarea
        ref={area}
        value={text}
        disabled={held && text === saved.current}
        aria-label={w.text}
        placeholder={w.text}
        onChange={(e) => type(e.target.value)}
        onKeyDown={(e) => {
          // Korean and Japanese: the Enter that ends a syllable is not this one.
          if (e.nativeEvent.isComposing || e.key !== 'Enter' || e.shiftKey) return
          e.preventDefault()
          if (e.ctrlKey || e.metaKey) return split()
          if (save()) onDone(true)
        }}
        onBlur={(e) => {
          if (!box.current?.contains(e.relatedTarget as Node | null)) save()
        }}
      />
      <div className="words-editor-foot">
        <TimeField label={w.start} frame={line.start} fps={fps} held={held} onFrame={when('start')} />
        <span aria-hidden="true">–</span>
        <TimeField label={w.end} frame={line.end} fps={fps} held={held} onFrame={when('end')} />
        {tag && <span className="words-tag">{tag}</span>}
        <span className="words-spring" />
        {/* The text cursor stays where it is while these are pressed. */}
        <button type="button" className="words-icon small" disabled={held} title={withKey(w.split, 'mod+enter')} aria-label={w.split} data-keeps-cursor="" onMouseDown={(e) => e.preventDefault()} onClick={split}>
          <Icon name="split" />
        </button>
        <button type="button" className="words-icon small" disabled={held || nextLine(line) === null} title={w.join} aria-label={w.join} data-keeps-cursor="" onMouseDown={(e) => e.preventDefault()} onClick={() => act(joinLine, 'joinLine')}>
          <Icon name="join" />
        </button>
        <button type="button" className="words-icon small" disabled={held} title={w.remove} aria-label={w.remove} aria-haspopup="menu" onClick={(e) => onRemove(e.currentTarget)}>
          <Icon name="trash" />
        </button>
      </div>
    </div>
  )
}

/** A time typed as seconds or minutes; Enter or leaving it keeps it, Escape puts it back. */
function TimeField({ label, frame, fps, held, onFrame }: { label: string; frame: number; fps: number; held: boolean; onFrame(f: number): void }) {
  const [typed, setTyped] = useState<string | null>(null)
  const keep = () => {
    if (typed === null) return
    setTyped(null)
    const f = parseTime(typed, fps)
    if (f === null) note(t().words.badTime)
    else if (f !== frame) onFrame(f)
  }
  return (
    <input
      type="text"
      className="words-time"
      aria-label={label}
      title={label}
      value={typed ?? lineTime(frame, fps)}
      disabled={held}
      onFocus={(e) => e.currentTarget.select()}
      onChange={(e) => setTyped(e.target.value)}
      onBlur={keep}
      onKeyDown={(e) => {
        if (e.key === 'Enter') {
          e.preventDefault()
          keep()
        } else if (e.key === 'Escape' && typed !== null) {
          e.preventDefault()
          setTyped(null)
        }
      }}
    />
  )
}
