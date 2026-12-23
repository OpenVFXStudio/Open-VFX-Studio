// Pauses and ums (the library's `pauses` section, opened from Clip and from a clip's menu): where nobody speaks, where
// somebody says "um", and where a sound has no word, each to hear with a press and to tick. Only what is ticked is cut, all in one step, through
// the dialog that a caption line is cut with (words/CutDialog.tsx).
import { useEffect, useRef, useState, type KeyboardEvent } from 'react'
import type { Range } from '@ovs/project'
import { useT } from '../i18n'
import { formatsOf } from '../i18n/format'
import { EmptyState } from '../panels/EmptyState'
import { endPart, playPart, usePart } from '../preview/part'
import { useStudio } from '../store'
import { sequenceShown } from '../timeline/act'
import { Leave } from '../ui/Leave'
import { CutDialog, type Cutting } from '../words/CutDialog'
import { lineTime } from '../words/lines'
import { Choice, NumberRow } from '../words/rows'
import { Unheard } from '../workspace/SaidList'
import { keyOf, SHORTEST, soundChosen, through, tick, useFound, useHeld, useLists, usePauses, type Found, type Kind } from './state'
import '../styles/words.css'
import '../styles/said.css'
import '../styles/pauses.css'

const set = usePauses.setState
/** What is played before and after a row, in seconds. */
const AROUND = 1
const KINDS = ['pauses', 'ums', 'sounds'] as const

export function PausesPanel() {
  const m = useT()
  const p = m.pauses
  const s = usePauses()
  const seq = useStudio(sequenceShown)
  const fps = useStudio((st) => st.project?.fps ?? 30)
  const lang = useStudio((st) => st.lang)
  const canChoose = useStudio((st) => soundChosen(st).length > 0)
  const held = useHeld()
  const { found, fresh, failed } = useFound()
  const [cutting, setCutting] = useState<Cutting | null>(null)
  const playing = usePart((x) => x.part?.id)
  // Another section: what plays stops.
  useEffect(() => endPart, [])
  if (!seq) return null

  const secs = (frames: number) => frames / fps
  const long = (r: Found) => r.end - r.start >= Math.round(s.atLeast * fps)
  const rows: Record<Kind, Found[]> = { pauses: (found?.pauses ?? []).filter(long), ums: found?.fillers ?? [], sounds: found?.sounds ?? [] }
  const shown = rows[s.kind]
  /** Files nobody has listened to, or not for the ums. */
  const unheard = found ? [...found.unheard, ...(found.noUms ?? [])] : []
  /** No ums where nobody has listened is not "0". */
  const counted = (kind: Kind) => found !== null && (rows[kind].length > 0 || kind === 'pauses' || !unheard.length)
  const isTicked = (kind: Kind) => (r: Found) => s.ticked.has(keyOf(kind, r))
  // What the filter hides is not cut, ticked or not.
  const chosen = KINDS.flatMap((kind) => rows[kind].filter(isTicked(kind)).map((r) => ({ kind, r })))
  const all = shown.length > 0 && shown.every(isTicked(s.kind))
  const some = !all && shown.some(isTicked(s.kind))
  const length = (frames: number) => m.words.cut.seconds(Math.round(secs(frames) * 10) / 10)
  const said = (kind: Kind, r: Found) => (r.text ? r.text : [r.before, r.after].filter(Boolean).join(' … ') || (kind === 'sounds' ? p.sound : p.pause))
  const play = (r: Found) => {
    const id = keyOf(s.kind, r)
    if (playing === id) return endPart()
    playPart({ id, from: Math.max(0, r.start - Math.round(AROUND * fps)), to: r.end + Math.round(AROUND * fps) })
  }
  const cut = () => {
    if (!found || !chosen.length) return
    endPart()
    const list = chosen.map(({ kind, r }) => ({ id: keyOf(kind, r), start: r.start, text: said(kind, r) })).sort((a, b) => a.start - b.start)
    const ranges: Range[] = chosen.map(({ r }) => ({ start: r.start, end: r.end }))
    setCutting({
      ranges,
      list,
      through: through(seq, found.music),
      breath: s.breath,
      // The clips a cut makes of a chosen one are chosen too.
      onCut: (created) => set((now) => ({ ticked: new Set(), clips: now.clips && [...now.clips, ...created] })),
    })
  }
  const empty = failed ?? (!found ? null : found.tracks.length === 0 ? p.noSound : !found.speaks ? p.silent : s.kind === 'pauses' ? p.none : unheard.length ? null : s.kind === 'ums' ? p.noUms : p.noSounds)

  return (
    <div className="words-panel pauses">
      <div className="pauses-top">
        <Choice
          label={p.where}
          value={s.clips ? 'clips' : 'all'}
          options={[
            { id: 'all', name: p.all },
            { id: 'clips', name: p.clips, off: !canChoose && !s.clips },
          ]}
          held={false}
          onChange={(v) => {
            const clips = v === 'clips' ? soundChosen(useStudio.getState()) : []
            set({ clips: clips.length ? clips : null })
          }}
        />
        <Choice label={p.what} value={s.kind} options={KINDS.map((id) => ({ id, name: counted(id) ? `${p[id]} ${rows[id].length}` : p[id] }))} held={false} onChange={(kind) => set({ kind })} />
        {s.kind === 'pauses' ? (
          <NumberRow label={p.atLeast} value={s.atLeast} min={SHORTEST} max={3} step={0.1} unit={p.unit} held={false} onLive={(atLeast) => set({ atLeast })} onChange={(atLeast) => set({ atLeast })} />
        ) : s.kind === 'ums' ? (
          <Words language={s.language ?? found?.language ?? null} lang={lang} />
        ) : (
          <p className="media-note">{p.soundsHint}</p>
        )}
      </div>
      {s.kind !== 'pauses' && <Unheard files={unheard} ums />}
      {s.kind === 'ums' && found && !unheard.length && <p className="media-note">{p.missed}</p>}
      {shown.length > 0 ? (
        <>
          <label className="pauses-all">
            <input type="checkbox" checked={all} ref={(el) => void (el && (el.indeterminate = some))} onChange={() => tick(shown.map((r) => keyOf(s.kind, r)), !all)} />
            <span>{p.every}</span>
          </label>
          <Rows
            kind={s.kind}
            rows={shown}
            playing={playing}
            at={(r) => lineTime(r.start, fps)}
            length={(r) => length(r.end - r.start)}
            onPlay={play}
          />
        </>
      ) : (
        <div className="pauses-none">{empty && <EmptyState icon="comment" text={empty} />}</div>
      )}
      <div className="pauses-end">
        <NumberRow label={p.breath} value={s.breath} min={0.1} max={0.8} step={0.1} unit={p.unit} held={false} onChange={(breath) => set({ breath })} />
        <div className="pauses-go">
          <span>{chosen.length ? p.ticked(chosen.length, length(chosen.reduce((n, { r }) => n + r.end - r.start, 0))) : p.nothing}</span>
          <button type="button" className="primary" disabled={held || !fresh || !chosen.length} onClick={cut}>
            {m.words.cut.go}
          </button>
        </div>
      </div>
      <Leave>{cutting && <CutDialog cut={cutting} onClose={() => setCutting(null)} />}</Leave>
    </div>
  )
}

/** The rows: arrows go up and down in them, Tab past them. */
function Rows({ kind, rows, playing, at, length, onPlay }: { kind: Kind; rows: readonly Found[]; playing: string | undefined; at(r: Found): string; length(r: Found): string; onPlay(r: Found): void }) {
  const p = useT().pauses
  const ticked = usePauses((s) => s.ticked)
  const list = useRef<HTMLUListElement>(null)
  const [here, setHere] = useState(0)
  const first = Math.min(here, rows.length - 1)
  const move = (e: KeyboardEvent) => {
    const by = e.key === 'ArrowDown' ? 1 : e.key === 'ArrowUp' ? -1 : 0
    if (!by) return
    e.preventDefault()
    e.stopPropagation()
    const li = (e.target as Element).closest('li')
    const next = by > 0 ? li?.nextElementSibling : li?.previousElementSibling
    next?.querySelector<HTMLElement>((e.target as Element).tagName === 'INPUT' ? 'input' : 'button')?.focus()
  }
  return (
    <ul ref={list} className="pauses-rows scroll-area" aria-label={p[kind]} onKeyDown={move}>
      {rows.map((r, i) => {
        const key = keyOf(kind, r)
        const on = playing === key
        const name = r.text ? p.um(r.text, at(r)) : kind === 'sounds' ? p.soundAt(at(r), length(r)) : p.pauseAt(at(r), length(r))
        return (
          <li key={key} data-testid="pause" className={on ? 'on' : undefined} onFocus={() => setHere(i)}>
            <input type="checkbox" aria-label={name} checked={ticked.has(key)} tabIndex={i === first ? 0 : -1} onChange={(e) => tick([key], e.target.checked)} />
            <button type="button" aria-label={on ? p.stop(name) : p.play(name)} title={on ? p.stop(name) : p.play(name)} aria-pressed={on} tabIndex={i === first ? 0 : -1} onClick={() => onPlay(r)}>
              <span className="when">{at(r)}</span>
              <span className="before">
                <bdi>{r.before}</bdi>
              </span>
              {r.text ? <mark>{r.text}</mark> : <i aria-hidden="true" />}
              <span className="after">{r.after}</span>
              <span className="long">{length(r)}</span>
            </button>
          </li>
        )
      })}
    </ul>
  )
}

/** Whose ums are looked for: the language as it was guessed or picked, and its words, which can be changed. */
function Words({ language, lang }: { language: string | null; lang: string }) {
  const p = useT().pauses
  const { lists, save } = useLists()
  const [typed, setTyped] = useState<string | null>(null)
  if (!lists) return null
  const f = formatsOf(lang)
  const now = language && lists.lists[language] ? language : 'en'
  const list = lists.lists[now] ?? []
  const keep = () => {
    if (typed === null) return
    setTyped(null)
    const next = [...new Set(typed.split(/[,、，\n]/).map((w) => w.trim()).filter(Boolean))]
    if (next.join() !== list.join()) void save(now, next)
  }
  return (
    <div className="pauses-words">
      <label className="words-look-row">
        <span className="prop-label">{p.language}</span>
        <select className="prop-select" value={now} onChange={(e) => (setTyped(null), set({ language: e.target.value }))}>
          {Object.keys(lists.lists).map((l) => (
            <option key={l} value={l}>
              {f.language(l)}
            </option>
          ))}
        </select>
      </label>
      <div className="pauses-list">
        <input
          type="text"
          aria-label={p.words}
          title={p.wordsHint}
          value={typed ?? f.list(list)}
          onChange={(e) => setTyped(e.target.value)}
          onBlur={keep}
          onKeyDown={(e) => {
            if (e.key === 'Enter') keep()
            else if (e.key === 'Escape' && typed !== null) {
              e.stopPropagation()
              setTyped(null)
            }
          }}
        />
        {lists.changed.includes(now) && (
          <button type="button" title={p.resetHint} onClick={() => void save(now, null)}>
            {p.reset}
          </button>
        )}
      </div>
    </div>
  )
}
