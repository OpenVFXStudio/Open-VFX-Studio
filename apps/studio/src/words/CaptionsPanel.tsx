// The Captions panel (the library's `captions` section, which it fills): every line of the caption tracks in one list that
// follows the playhead, its words and times edited in place. Only the rows in sight are drawn, so a thousand lines scroll
// as ten do. Everything it does is a plan of lines.ts, applied as one edit; the lines chosen here are the ones chosen on
// the timeline.
import { useEffect, useMemo, useRef, useState, type MouseEvent } from 'react'
import { freshLook, moveItems, newId } from '@ovs/project'
import { useT } from '../i18n'
import { typedNumber } from '../i18n/format'
import { EmptyState } from '../panels/EmptyState'
import { agentBusy, useStudio } from '../store'
import { chooseSubtitles, saveSubtitles } from '../subtitles/files'
import { applyPlan, note } from '../timeline/act'
import { deletePlan } from '../timeline/edits'
import { trackCalled } from '../timeline/rows'
import { newTrackName, newTrackOps } from '../timeline/trackEdits'
import { ContextMenu, menuAtAnchor, type MenuAt, type MenuItem } from '../ui/ContextMenu'
import { Leave } from '../ui/Leave'
import { CutDialog } from './CutDialog'
import { addLinePlan } from './addLine'
import { edit, lineNow, sequenceNow } from './edit'
import { FromSpeechButton, useFromSpeech } from './FromSpeech'
import { Icon } from './Icon'
import { LineList } from './LineList'
import { joinLine, lineAt, linesOf, lineTime, matches, nextLine, replaceIn, type Find, type Line } from './lines'
import '../styles/words.css'
import { keyLabel } from '../timeline/commands'

const NONE: Find = { text: '', exact: false }
/** The track shown, kept while the window is open: leaving the panel and coming back changes nothing. */
let lastTrack: string | null = null

export function CaptionsPanel() {
  const m = useT()
  const w = m.words
  const fps = useStudio((s) => s.project?.fps ?? 30)
  const seq = useStudio((s) => (s.currentSequence ? s.sequences.get(s.currentSequence) : undefined))
  const held = useStudio(agentBusy)
  const selection = useStudio((s) => s.selection)
  const [picked, setPicked] = useState<string | null>(lastTrack)
  const [find, setFind] = useState<Find>(NONE)
  const [replacing, setReplacing] = useState(false)
  const [editing, setEditing] = useState<string | null>(null)
  const [shifting, setShifting] = useState(false)
  /** The lines "Cut it from the video" was picked for: its dialog is open. */
  const [cutting, setCutting] = useState<readonly Line[] | null>(null)
  const [menu, setMenu] = useState<{ at: MenuAt; items: MenuItem[]; label: string } | null>(null)

  const speech = useFromSpeech()
  const tracks = seq?.tracks
  const captionTracks = useMemo(() => (tracks ?? []).filter((x) => x.kind === 'caption'), [tracks])
  // A track that is gone (another project, deleted) shows all of them.
  const track = picked !== null && captionTracks.some((x) => x.id === picked) ? picked : null
  const all = useMemo(() => linesOf(tracks ?? [], track), [tracks, track])
  const lines = useMemo(() => (find.text ? all.filter((l) => matches(l.text.normalize('NFC'), find).length > 0) : all), [all, find])
  const chosen = useMemo(() => new Set(selection), [selection])
  const chosenLines = lines.filter((l) => chosen.has(l.id))
  const called = (id: string) => trackCalled(tracks!, tracks!.findIndex((x) => x.id === id))

  const show = (id: string | null) => {
    lastTrack = id
    setPicked(id)
    setEditing(null)
  }
  const addTrack = () => {
    const s = sequenceNow()
    const { project, applyLocal } = useStudio.getState()
    if (!s || !project) return
    const id = newId('t')
    void applyLocal(newTrackOps(s.id, s.tracks, { kind: 'caption', name: newTrackName(s.tracks, 'caption'), id, patch: { look: freshLook(project) } }))
    show(id)
  }
  const pickTrack = (e: MouseEvent<HTMLElement>) =>
    setMenu({
      at: menuAtAnchor(e.currentTarget),
      label: w.captions,
      items: [
        ...(captionTracks.length > 1 ? [{ id: 'all', label: w.allTracks, checked: track === null, run: () => show(null) }] : []),
        ...captionTracks.map((x) => ({ id: x.id, label: called(x.id), checked: track === x.id || captionTracks.length === 1, run: () => show(x.id) })),
        { id: 'new', label: w.newTrack, separatorBefore: true, disabled: held, run: addTrack },
      ],
    })
  const addLine = () => {
    const s = sequenceNow()
    const { project, playhead } = useStudio.getState()
    if (!s || !project) return
    const made = addLinePlan(s, track, playhead, project)
    if (made === 'full') return note(w.noRoom)
    if ('locked' in made) return void applyPlan(s, { ops: [], stopped: { why: 'locked', track: made.locked } })
    void useStudio.getState().applyLocal(made.ops)
    setFind(NONE)
    useStudio.getState().setPlayhead(made.start)
    useStudio.getState().setSelection([made.id])
    setEditing(made.id)
  }
  const removeOnly = (ids: readonly string[]) => {
    if (edit((s) => deletePlan(s, ids))) setEditing(null)
  }
  const removeItems = (ids: readonly string[]): MenuItem[] => [
    { id: 'only', label: w.removeOnly(ids.length), danger: true, shortcut: keyLabel('delete'), disabled: held, run: () => removeOnly(ids) },
    { id: 'cut', label: w.cutOut, disabled: held, run: () => startCut(ids) },
  ]
  const startCut = (ids: readonly string[]) => {
    setEditing(null)
    const s = sequenceNow()
    if (s) setCutting(linesOf(s.tracks, null).filter((l) => ids.includes(l.id)))
  }
  const lineMenu = (at: MenuAt, line: Line) => {
    const ids = chosen.has(line.id) ? chosenLines.map((l) => l.id) : [line.id]
    setMenu({
      at,
      label: w.lineLabel(lineTime(line.start, fps), line.text),
      items: [
        {
          id: 'join',
          label: w.join,
          disabled: held || nextLine(line) === null,
          run: () =>
            void edit((s) => {
              const l = lineNow(s, line.id)
              return l ? joinLine(s, l) : null
            }, 'joinLine'),
        },
        { id: 'shift', label: w.shift, disabled: held, run: () => setShifting(true) },
        ...removeItems(ids).map((i, k) => (k === 0 ? { ...i, separatorBefore: true } : i)),
      ],
    })
  }
  const more = (e: MouseEvent<HTMLElement>) =>
    setMenu({
      at: menuAtAnchor(e.currentTarget),
      label: w.more,
      items: [
        ...(speech ? [{ id: 'speech', label: speech.need ? w.speech.needs : speech.name, disabled: speech.off, run: speech.run }] : []),
        { id: 'shift', label: w.shift, disabled: held || !lines.length, run: () => setShifting(true) },
        { id: 'bringIn', label: m.subtitles.bringIn, separatorBefore: true, disabled: held, run: () => void chooseSubtitles() },
        { id: 'save', label: m.subtitles.save, disabled: !all.length, run: () => void saveSubtitles(track) },
      ],
    })
  const replaceAll = (to: string) => {
    let n = 0
    const done = edit((s) => {
      const p = replaceIn(s, linesOf(s.tracks, track), find, to)
      n = p.lines
      return p
    }, 'replaceText')
    if (done) note(w.replaced(n))
  }

  if (!seq) return null
  const shownTrack = track ?? (captionTracks.length === 1 ? captionTracks[0]!.id : null)
  return (
    <div className="words-panel">
      <div className="words-head">
        <button type="button" className="words-track" aria-haspopup="menu" onClick={pickTrack}>
          <span>{shownTrack !== null ? called(shownTrack) : captionTracks.length ? w.allTracks : w.captions}</span>
          <Icon name="chevron" />
        </button>
        <span className="words-count">{find.text ? w.found(lines.length, all.length) : w.count(all.length)}</span>
        <button type="button" className="words-icon" title={w.addHint} aria-label={w.addHint} disabled={held} onClick={addLine}>
          <Icon name="plus" />
        </button>
        <button type="button" className="words-icon" title={w.more} aria-label={w.more} aria-haspopup="menu" onClick={more}>
          <Icon name="more" />
        </button>
      </div>
      {all.length > 0 && <FindBar find={find} onFind={setFind} open={replacing} onOpen={setReplacing} held={held} onReplaceAll={replaceAll} />}
      {shifting && (
        <ShiftBar
          fps={fps}
          chosen={chosenLines.length}
          onClose={() => setShifting(false)}
          onShift={(delta, scope) => {
            const first = chosenLines[0] ?? lines[Math.max(0, lineAt(lines, useStudio.getState().playhead))]
            const ids = (scope === 'chosen' ? chosenLines : scope === 'later' && first ? lines.filter((l) => l.start >= first.start) : lines).map((l) => l.id)
            edit((s) => moveItems(s, ids, { delta, trackDelta: 0, keepTracks: true }), 'shiftLines')
          }}
        />
      )}
      {lines.length ? (
        <LineList
          lines={lines}
          tags={track === null && captionTracks.length > 1}
          find={find}
          fps={fps}
          held={held}
          chosen={chosen}
          editing={editing}
          onEdit={setEditing}
          onRemove={removeOnly}
          onMenu={lineMenu}
          onRemoveMenu={(el, line) => setMenu({ at: menuAtAnchor(el), label: w.remove, items: removeItems([line.id]) })}
        />
      ) : (
        <EmptyState
          icon="comment"
          text={find.text ? w.nothingFound : captionTracks.length > 1 && track !== null ? w.emptyTrack : w.empty}
          action={
            find.text ? undefined : (
              <>
                {speech && (
                  <div className="words-speech">
                    <FromSpeechButton tool={speech} />
                  </div>
                )}
                <div className="words-empty-actions">
                  <button type="button" className={speech && !speech.need ? undefined : 'primary'} disabled={held} onClick={addLine}>
                    {w.add}
                  </button>
                  <button type="button" disabled={held} onClick={() => void chooseSubtitles()}>
                    {m.subtitles.fromFile}
                  </button>
                </div>
              </>
            )
          }
        />
      )}
      {speech?.asks}
      <Leave>{cutting && <CutDialog lines={cutting} onClose={() => setCutting(null)} />}</Leave>
      <Leave>{menu && <ContextMenu at={menu.at} label={menu.label} items={menu.items} onClose={() => setMenu(null)} />}</Leave>
    </div>
  )
}

function FindBar({ find, onFind, open, onOpen, held, onReplaceAll }: { find: Find; onFind(f: Find): void; open: boolean; onOpen(v: boolean): void; held: boolean; onReplaceAll(to: string): void }) {
  const w = useT().words
  const [to, setTo] = useState('')
  return (
    <div className="words-find" role="search">
      <div className="words-find-row">
        <span className="words-field">
          <input
            type="text"
            value={find.text}
            placeholder={w.search}
            aria-label={w.search}
            onChange={(e) => onFind({ ...find, text: e.target.value })}
            onKeyDown={(e) => {
              if (e.key !== 'Escape' || !find.text) return
              e.stopPropagation()
              onFind({ ...find, text: '' })
            }}
          />
          {find.text && (
            <button type="button" className="words-icon tiny" title={w.closeSearch} aria-label={w.closeSearch} onClick={() => onFind({ ...find, text: '' })}>
              <Icon name="close" />
            </button>
          )}
          <button type="button" className={find.exact ? 'words-icon tiny on' : 'words-icon tiny'} aria-pressed={find.exact} title={w.matchCase} aria-label={w.matchCase} onClick={() => onFind({ ...find, exact: !find.exact })}>
            Aa
          </button>
        </span>
        <button type="button" className={open ? 'words-icon on' : 'words-icon'} aria-expanded={open} title={w.replace} aria-label={w.replace} onClick={() => onOpen(!open)}>
          <Icon name="replace" />
        </button>
      </div>
      {open && (
        <form
          className="words-find-row"
          onSubmit={(e) => {
            e.preventDefault()
            onReplaceAll(to)
          }}
        >
          <span className="words-field">
            <input type="text" value={to} placeholder={w.replaceWith} aria-label={w.replaceWith} onChange={(e) => setTo(e.target.value)} />
          </span>
          <button type="submit" className="words-button" disabled={held || !find.text}>
            {w.replaceAll}
          </button>
        </form>
      )}
    </div>
  )
}

const SCOPES = ['chosen', 'later', 'all'] as const
type Scope = (typeof SCOPES)[number]
/** Moves lines in time: how far, and which. It stays open, since getting it right takes a few tries. */
function ShiftBar({ fps, chosen, onShift, onClose }: { fps: number; chosen: number; onShift(delta: number, scope: Scope): void; onClose(): void }) {
  const w = useT().words
  const [by, setBy] = useState('')
  const [scope, setScope] = useState<Scope>(chosen > 1 ? 'chosen' : 'later')
  const input = useRef<HTMLInputElement>(null)
  useEffect(() => input.current?.focus(), [])
  const delta = Math.round((typedNumber(by) || 0) * fps)
  return (
    <form
      className="words-shift"
      aria-label={w.shiftTitle}
      onSubmit={(e) => {
        e.preventDefault()
        if (delta) onShift(delta, scope)
      }}
      onKeyDown={(e) => {
        if (e.key !== 'Escape') return
        e.stopPropagation()
        onClose()
      }}
    >
      <label>
        <span>{w.shiftBy}</span>
        <input ref={input} type="text" value={by} placeholder={w.shiftHint} onChange={(e) => setBy(e.target.value)} />
      </label>
      <label>
        <span>{w.shiftWhich}</span>
        <select value={scope} onChange={(e) => setScope(e.target.value as Scope)}>
          {SCOPES.map((k) => (
            <option key={k} value={k} disabled={k === 'chosen' && !chosen}>
              {w.shiftScope[k]}
            </option>
          ))}
        </select>
      </label>
      <div className="words-shift-end">
        <button type="button" className="words-button" onClick={onClose}>
          {w.close}
        </button>
        <button type="submit" className="words-button strong" disabled={!delta}>
          {w.shiftGo}
        </button>
      </div>
    </form>
  )
}
