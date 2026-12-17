// The Effects section of the Properties section (stage 1 of Open-VFX-Studio-dev
// specs/2026-12-17-effects-keyframes-speed-design.md): a clip's built-in effects (shake, zoom punch, push-in, flash)
// in one list, in order: drag the handle (or use the arrow keys on it) to reorder, switch on and off, remove; each
// effect's settings under it; Add effect at the right of the section's heading. An effect's defaults and keys always
// come from the core's one generator (POST /api/presets/channels): adding one or changing a setting asks for them,
// then sends one setItem with the whole new list, so every gesture is one undo step. Settings are plain numbers in
// stage 1 (no keys on them).
// Stage 3 puts page effects (names with '/') in the same list, and "Describe a new effect…" at the end of Add effect.
import { useEffect, useRef, useState, type KeyboardEvent } from 'react'
import { newId, PRESET_EFFECTS, type ClipItem, type Op, type PresetEffect } from '@ovs/project'
import { itemTimelineFrame } from '@ovs/project/resolve'
import { clipSpeedMap, isReverse } from '@ovs/project/timemap'
import { api, ApiError } from '../api'
import { useT } from '../i18n'
import { useStudio } from '../store'
import { ContextMenu, type MenuAt } from '../ui/ContextMenu'
import { Leave } from '../ui/Leave'
import { KeyedRow } from './KeyedRow'

type Kind = PresetEffect['effect']
type Settings = PresetEffect['settings']
type Channels = PresetEffect['channels']

/** Strength as shown: the slider's ends are the generator's limits (presets.rs `in_range`, pinned by a test), so a
 *  typed value is held to them. Shown = stored × factor. */
export const STRENGTH_LIMITS: Record<Kind, { min: number; max: number; factor?: number; unit: 'px' | 'percent' }> = {
  shake: { min: 1, max: 200, unit: 'px' },
  zoomPunch: { min: 1, max: 200, factor: 100, unit: 'percent' },
  pushIn: { min: -90, max: 200, factor: 100, unit: 'percent' },
  flash: { min: 0, max: 100, factor: 100, unit: 'percent' },
}

/** A shake's speed per second, and the speed of one saved without it (presets.rs `DEFAULT_SPEED`); pinned by the
 *  same test. */
export const SPEED_LIMITS = { min: 1, max: 30, unset: 12 }

/** A zoom punch of one frame has no peak (presets.rs), so it is at least two. */
const minFrames = (kind: Kind) => (kind === 'zoomPunch' ? 2 : 1)

const same = (a: Settings, b: Settings) => {
  const ra = a as Record<string, unknown>
  const rb = b as Record<string, unknown>
  return Object.keys({ ...a, ...b }).every((k) => ra[k] === rb[k])
}

/** The newest ask to the core per clip and effect (`<clip> <effect>`). Module-wide, so an answer to an ask made by a
 *  panel since closed cannot overwrite a newer edit made after the panel was opened again. */
const asks = new Map<string, number>()

export type EffectsListProps = {
  sequence: string
  item: ClipItem
  fps: number
  /** The clip's key time at the playhead, and the key times it shows on the timeline (inclusive, lowest first). */
  keyFrame: number
  range: { from: number; to: number }
  /** The playhead is on the clip (in timeline frames: frames just off a slowed clip round to its end key times). */
  onClip: boolean
  /** Edits wait (an agent is working). */
  held: boolean
  /** Moves the playhead to a key time of the clip. */
  onJump(f: number): void
}

export function EffectsList(p: EffectsListProps) {
  const t = useT()
  const m = t.effects
  const list = p.item.effects ?? []
  // Settings sent to the core and not yet back: shown meanwhile. The newest ask per effect wins; an older answer that
  // comes later is dropped.
  const [pending, setPending] = useState<Record<string, Settings>>({})
  const [menu, setMenu] = useState<MenuAt | null>(null)
  const addRef = useRef<HTMLButtonElement>(null)
  const dragging = useRef<string | null>(null)
  const [over, setOver] = useState<string | null>(null)
  // A handle moved with the keys keeps focus once the list shows the new order.
  const refocus = useRef<{ id: string; order: string } | null>(null)
  const listRef = useRef<HTMLUListElement>(null)
  const order = list.map((e) => e.id).join(' ')
  useEffect(() => {
    const r = refocus.current
    if (!r || r.order !== order) return
    refocus.current = null
    listRef.current?.querySelector<HTMLElement>(`[data-fx-grip="${r.id}"]`)?.focus()
  }, [order])

  // The clip as the store has it now (an answer from the core may come after other edits).
  const latest = (): ClipItem | undefined => {
    const found = useStudio
      .getState()
      .sequences.get(p.sequence)
      ?.tracks.flatMap((tr) => tr.items)
      .find((i) => i.id === p.item.id)
    return found?.type === 'clip' ? found : undefined
  }
  const write = (base: ClipItem, effects: PresetEffect[]) =>
    void useStudio.getState().applyLocal([{ op: 'setItem', sequence: p.sequence, item: base.id, patch: { effects }, expect: base.version } as Op])
  const toast = (msg: string) => useStudio.getState().showToast(msg)
  const why = (e: unknown) => (e instanceof ApiError ? e.error.message : e instanceof Error ? e.message : String(e))
  type Answer = { settings: Settings; channels: Channels }
  const ask = (body: { effect: Kind; settings: Settings } | { effect: Kind; at: number }) =>
    api.post<Answer>('/api/presets/channels', { ...body, fps: p.fps })

  const add = async (kind: Kind) => {
    // The core's defaults, at the playhead; off the clip, at its nearest end.
    const at = Math.min(p.range.to, Math.max(p.range.from, p.keyFrame))
    let answer: Answer
    try {
      answer = await ask({ effect: kind, at })
    } catch (e) {
      toast(m.addFailed(why(e)))
      return
    }
    const now = latest()
    if (now) write(now, [...(now.effects ?? []), { id: newId('fx'), effect: kind, on: true, settings: answer.settings, channels: answer.channels }])
  }

  const change = async (fx: PresetEffect, settings: Settings) => {
    const key = `${p.item.id} ${fx.id}`
    const n = (asks.get(key) ?? 0) + 1
    asks.set(key, n)
    const newest = () => asks.get(key) === n
    setPending((ps) => ({ ...ps, [fx.id]: settings }))
    try {
      const { channels } = await ask({ effect: fx.effect, settings })
      if (!newest()) return
      const now = latest()
      const effects = now?.effects ?? []
      if (now && effects.some((e) => e.id === fx.id)) write(now, effects.map((e) => (e.id === fx.id ? { ...e, settings, channels } : e)))
    } catch (e) {
      if (newest()) toast(m.changeFailed(why(e)))
    } finally {
      if (newest())
        setPending((ps) => {
          const { [fx.id]: _, ...rest } = ps
          return rest
        })
    }
  }
  const set = (fx: PresetEffect, patch: Partial<Settings>) => {
    const base = pending[fx.id] ?? fx.settings
    const next = { ...base, ...patch }
    if (!same(next, base)) void change(fx, next)
  }

  const move = (from: number, to: number) => {
    if (p.held || from === to || from < 0 || to < 0 || from >= list.length || to >= list.length) return false
    const next = [...list]
    const [fx] = next.splice(from, 1)
    next.splice(to, 0, fx!)
    write(p.item, next)
    return true
  }
  const onGripKey = (e: KeyboardEvent, i: number, id: string) => {
    const to = e.key === 'ArrowUp' ? i - 1 : e.key === 'ArrowDown' ? i + 1 : null
    if (to === null) return
    e.preventDefault()
    const next = [...list.map((x) => x.id)]
    next.splice(i, 1)
    next.splice(to, 0, id)
    if (move(i, to)) refocus.current = { id, order: next.join(' ') }
  }

  const onClip = p.onClip
  const map = clipSpeedMap(p.item)
  const reversed = map !== null && isReverse(map.speed)

  return (
    <>
      {/* The section's heading with Add effect at its right, so adding is never a scroll past every effect away (the
          Media list's quiet top row, DESIGN.md §5). */}
      <div className="props-section-head">
        <h3>{m.title}</h3>
        <button
          ref={addRef}
          type="button"
          className="fx-add"
          aria-haspopup="menu"
          aria-expanded={menu !== null}
          disabled={p.held}
          onClick={() => {
            const r = addRef.current!.getBoundingClientRect()
            setMenu({ x: r.left, y: r.bottom + 4, back: addRef.current })
          }}
        >
          {m.add}
        </button>
      </div>
      {list.length > 0 && (
        <ul className="fx-list" ref={listRef}>
          {list.map((fx, i) => {
            const s = pending[fx.id] ?? fx.settings
            const name = m.name[fx.effect]
            const strength = STRENGTH_LIMITS[fx.effect]
            const lo = minFrames(fx.effect)
            // A clip with speed may never show the effect's start (null): it then says on which side of the clip it is.
            const startFrame = itemTimelineFrame(p.item, s.at)
            const start = startFrame === null ? null : t.preview.timecode(startFrame, p.fps)
            const before = reversed ? s.at > p.range.to : s.at < p.range.from
            const cls = ['fx-item', fx.on ? '' : 'is-off', over === fx.id ? 'is-over' : ''].filter(Boolean).join(' ')
            return (
              <li
                key={fx.id}
                className={cls}
                onDragOver={(e) => {
                  if (dragging.current === null || p.held) return
                  e.preventDefault()
                  setOver(fx.id)
                }}
                onDragLeave={() => setOver((o) => (o === fx.id ? null : o))}
                onDrop={(e) => {
                  const from = list.findIndex((x) => x.id === dragging.current)
                  dragging.current = null
                  setOver(null)
                  if (from < 0) return
                  e.preventDefault()
                  move(from, i)
                }}
              >
                <div className="fx-head">
                  <button
                    type="button"
                    className="fx-grip"
                    data-fx-grip={fx.id}
                    draggable={!p.held}
                    disabled={p.held}
                    aria-label={m.move(name)}
                    title={m.move(name)}
                    onDragStart={(e) => {
                      dragging.current = fx.id
                      const dt = e.dataTransfer
                      if (dt) {
                        dt.effectAllowed = 'move'
                        dt.setData('text/plain', name)
                        const row = e.currentTarget.closest('li')
                        if (row) dt.setDragImage(row, 16, 16)
                      }
                    }}
                    onDragEnd={() => {
                      dragging.current = null
                      setOver(null)
                    }}
                    onKeyDown={(e) => onGripKey(e, i, fx.id)}
                  >
                    <svg viewBox="0 0 12 12" aria-hidden="true">
                      <circle cx="4" cy="3" r="1" />
                      <circle cx="8" cy="3" r="1" />
                      <circle cx="4" cy="6" r="1" />
                      <circle cx="8" cy="6" r="1" />
                      <circle cx="4" cy="9" r="1" />
                      <circle cx="8" cy="9" r="1" />
                    </svg>
                  </button>
                  <h4 className="fx-name">{name}</h4>
                  <input type="checkbox" aria-label={m.on(name)} title={m.on(name)} checked={fx.on} disabled={p.held} onChange={() => write(p.item, list.map((x) => (x.id === fx.id ? { ...x, on: !x.on } : x)))} />
                  <button
                    type="button"
                    className="fx-remove"
                    aria-label={m.remove(name)}
                    title={m.remove(name)}
                    disabled={p.held}
                    onClick={() => write(p.item, list.filter((x) => x.id !== fx.id))}
                  >
                    <svg viewBox="0 0 12 12" aria-hidden="true">
                      <path d="M3 3l6 6M9 3l-6 6" />
                    </svg>
                  </button>
                </div>
                <KeyedRow
                  id={`${fx.id}-strength`}
                  label={m.strength}
                  keyed={s.strength}
                  keys={false}
                  keyFrame={0}
                  range={{ from: 0, to: 0 }}
                  onItem
                  min={strength.min}
                  max={strength.max}
                  step={1}
                  {...(strength.factor !== undefined ? { factor: strength.factor } : {})}
                  unit={m.unit[strength.unit]}
                  held={p.held}
                  onChange={(v) => typeof v === 'number' && set(fx, { strength: v })}
                  onJump={() => undefined}
                />
                {fx.effect === 'shake' && (
                  <KeyedRow
                    id={`${fx.id}-speed`}
                    label={m.speed}
                    keyed={s.speed ?? SPEED_LIMITS.unset}
                    keys={false}
                    keyFrame={0}
                    range={{ from: 0, to: 0 }}
                    onItem
                    min={SPEED_LIMITS.min}
                    max={SPEED_LIMITS.max}
                    step={1}
                    unit={m.unit.perSecond}
                    held={p.held}
                    onChange={(v) => typeof v === 'number' && set(fx, { speed: v })}
                    onJump={() => undefined}
                  />
                )}
                <KeyedRow
                  id={`${fx.id}-length`}
                  label={m.length}
                  keyed={s.length}
                  keys={false}
                  keyFrame={0}
                  range={{ from: 0, to: 0 }}
                  onItem
                  factor={1 / p.fps}
                  min={0.1}
                  max={5}
                  step={0.05}
                  lo={lo / p.fps}
                  hi={Infinity}
                  unit={m.unit.seconds}
                  held={p.held}
                  // Seconds to whole frames; the core says so plainly if it is too long.
                  onChange={(v) => typeof v === 'number' && set(fx, { length: Math.max(lo, Math.round(v)) })}
                  onJump={() => undefined}
                />
                {fx.effect === 'flash' && (
                  <div className="prop-row">
                    <span className="prop-label">{m.colour}</span>
                    <ColourField label={m.colour} value={s.color ?? '#ffffff'} disabled={p.held} onCommit={(c) => set(fx, { color: c })} />
                  </div>
                )}
                <div className="fx-at">
                  {start !== null ? (
                    <button type="button" className="fx-start" title={m.startsAt(start)} onClick={() => p.onJump(s.at)}>
                      {m.startsAt(start)}
                    </button>
                  ) : (
                    <span className="fx-start">{before ? m.startsBefore : m.startsAfter}</span>
                  )}
                  <button type="button" disabled={p.held || !onClip || s.at === p.keyFrame} onClick={() => set(fx, { at: p.keyFrame })}>
                    {m.moveToPlayhead}
                  </button>
                </div>
              </li>
            )
          })}
        </ul>
      )}
      <Leave>{menu && <ContextMenu at={menu} label={m.add} items={PRESET_EFFECTS.map((k) => ({ id: k, label: m.name[k], run: () => void add(k) }))} onClose={() => setMenu(null)} />}</Leave>
    </>
  )
}

/** A colour well that sends its colour once it is chosen (the picker's `change`), not on every move inside it. */
function ColourField({ label, value, disabled, onCommit }: { label: string; value: string; disabled: boolean; onCommit(c: string): void }) {
  const ref = useRef<HTMLInputElement>(null)
  const [draft, setDraft] = useState<string | null>(null)
  const commit = useRef(onCommit)
  commit.current = onCommit
  useEffect(() => {
    const el = ref.current
    if (!el) return
    const done = () => {
      setDraft(null)
      commit.current(el.value.toLowerCase())
    }
    el.addEventListener('change', done)
    return () => el.removeEventListener('change', done)
  }, [])
  useEffect(() => {
    if (disabled) setDraft(null)
  }, [disabled])
  return (
    <input
      ref={ref}
      type="color"
      className="fx-colour"
      aria-label={label}
      value={draft ?? value}
      disabled={disabled}
      // Moves inside the picker only show; the change event above sends.
      onChange={(e) => e.nativeEvent.type === 'input' && setDraft(e.target.value)}
      onBlur={() => setDraft(null)}
    />
  )
}
