// The Effects section of the Properties section (stage 1 of Open-VFX-Studio-dev
// specs/2026-12-17-effects-keyframes-speed-design.md): a clip's built-in effects (shake, zoom punch, push-in, flash)
// in one list, in order: drag the handle (or use the arrow keys on it) to reorder, switch on and off, remove; each
// effect's settings under it; Add effect at the right of the section's heading. An effect's defaults and keys always
// come from the core's one generator (POST /api/presets/channels): adding one or changing a setting asks for them,
// then sends one setItem with the whole new list, so every gesture is one undo step. Settings are plain numbers in
// stage 1 (no keys on them).
//
// Stage 3 (Task 15 of Open-VFX-Studio-dev plans/2026-12-18-effect-pages) puts page effects (names with '/') in the
// same list: a page's card looks like a preset's (its title from its header, `ko` in Korean), its settings under it
// built from the header (PageEffectSettings: numbers take keys), and ⋯ opens its menu (Keep for every project). A page
// whose file is missing or whose header fails shows its path and why under it. Add effect lists, from the effect
// catalog (GET /api/effects, read again whenever the effects change), Built in (presets and built-in pages, by
// title), Kept (a right-click removes one, after the app asks), In this project (pages that are not copies of a
// built-in or kept one), then "Describe a new effect…" (the agent, with a draft naming the clip). Adding a page copies
// it into the project (POST /api/effects/use) and sends one setItem with its header's defaults.
import { useEffect, useRef, useState, type KeyboardEvent } from 'react'
import { isPageEffect, newId, PRESET_EFFECTS, type AdjustmentItem, type ClipEffect, type ClipItem, type Op, type PageEffect, type PresetEffect, type SettingValue } from '@ovs/project'
import { itemTimelineFrame } from '@ovs/project/resolve'
import { clipSpeedMap, isReverse } from '@ovs/project/timemap'
import type { EffectHeader, SettingSpec } from '@ovs/scene/effect-protocol'
import { api } from '../api'
import { plainError } from '../errors'
import { effectWords } from '../cardWords'
import { refreshEffectCatalog, useEffectCatalog, type EffectCard, type EffectCatalog } from '../effectCatalog'
import { useT } from '../i18n'
import { effectRequest } from '../effectAdd'
import { HUMAN, useStudio } from '../store'
import { askConfirm } from '../ui/ConfirmDialog'
import { ContextMenu, isMenuKey, menuAtAnchor, menuAtElement, type MenuAt, type MenuItem } from '../ui/ContextMenu'
import { Leave } from '../ui/Leave'
import { isCutCard } from '../timeline/cutPages'
import { MakeLine } from './agent/MakeLine'
import { ColourField } from './ColourField'
import { KeyedRow } from './KeyedRow'
import { PageEffectSettings } from './PageEffectSettings'
import { timeCode } from '../timeline/time'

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
  /** An adjustment clip takes the built-in effects only. */
  item: ClipItem | AdjustmentItem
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
  /** The playhead (timeline frames), and the clip's key time there now: page settings take keys. */
  playhead: number
  keyFrameNow(): number
}

/** A setting's value as a page starts with it: the header's default. */
/** How many settings rows each page effect had when its header was last read (by project folder and path): its card
 *  keeps that room while the effects are read again, so the list does not jump when they come. */
const knownRows = new Map<string, number>()

/** Forgets the rows seen (tests). */
export function resetSettingRooms(): void {
  knownRows.clear()
}

export function headerDefaults(specs: readonly SettingSpec[]): Record<string, SettingValue> {
  const out: Record<string, SettingValue> = {}
  for (const s of specs) out[s.name] = s.default
  return out
}

/** The project's effects that Add effect lists under In this project: not one whose header cannot be read (it cannot
 *  be added), and not an unchanged copy of a built-in or kept effect (`copyOf`: the core says so only while the bytes
 *  are the same; that one is listed already, and using it again reuses the copy). An edited copy is listed. */
export function projectChoices(c: EffectCatalog): EffectCard[] {
  return c.project.filter((p) => !p.error && !p.copyOf && !isCutCard(p))
}

export function EffectsList(p: EffectsListProps) {
  const t = useT()
  const m = t.effects
  const list: ClipEffect[] = p.item.effects ?? []
  const adjusts = p.item.type === 'adjustment'
  // Settings sent to the core and not yet back: shown meanwhile. The newest ask per effect wins; an older answer that
  // comes later is dropped.
  const [pending, setPending] = useState<Record<string, Settings>>({})
  const [menu, setMenu] = useState<MenuAt | null>(null)
  // A page card's menu (⋯), and a kept effect's (a right-click in Add effect).
  const [pageMenu, setPageMenu] = useState<{ at: MenuAt; fx: PageEffect; title: string } | null>(null)
  const [keptMenu, setKeptMenu] = useState<{ at: MenuAt; card: EffectCard } | null>(null)
  const lang = useStudio((s) => s.lang)
  const { catalog, cards, fresh, error: catalogError } = useEffectCatalog()
  const dir = useStudio((s) => s.dir)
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
  const latest = (): ClipItem | AdjustmentItem | undefined => {
    const found = useStudio
      .getState()
      .sequences.get(p.sequence)
      ?.tracks.flatMap((tr) => tr.items)
      .find((i) => i.id === p.item.id)
    return found?.type === 'clip' || found?.type === 'adjustment' ? found : undefined
  }
  const write = (base: ClipItem | AdjustmentItem, effects: ClipEffect[]) =>
    void useStudio.getState().applyLocal([{ op: 'setItem', sequence: p.sequence, item: base.id, patch: { effects }, expect: base.version } as Op])
  const toast = (msg: string) => useStudio.getState().showToast(msg)
  const why = (e: unknown) => plainError(e, t)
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

  /** A page effect from the catalog: copied into the project (a built-in or kept one; a project one answers its own
   *  path), then added after the others with its header's defaults, in one edit. */
  const addPage = async (c: EffectCard) => {
    let answer: { path: string; header: EffectHeader }
    try {
      answer = await api.post<{ path: string; header: EffectHeader }>('/api/effects/use', { use: c.use, actor: HUMAN })
    } catch (e) {
      toast(m.addFailed(why(e)))
      return
    }
    // Its card is read before it shows, so the new card has its settings at once (never "not found" first).
    await refreshEffectCatalog()
    const now = latest()
    if (now) write(now, [...(now.effects ?? []), { id: newId('fx'), effect: answer.path as PageEffect['effect'], on: true, settings: headerDefaults(answer.header.settings) }])
  }
  /** The clip a new effect is being asked for (Make with agent): its line shows under the heading. */
  const [asking, setAsking] = useState<string | null>(null)
  const keep = async (fx: PageEffect, title: string) => {
    try {
      await api.post('/api/effects/keep', { path: fx.effect, actor: HUMAN })
    } catch (e) {
      toast(m.keepFailed(why(e)))
      return
    }
    toast(m.keptDone(title))
    void refreshEffectCatalog()
  }
  const removeKept = async (c: EffectCard) => {
    if (!(await askConfirm(m.removeKeptAsk(effectWords(c, lang).title), m.removeKeptOk, undefined, true))) return
    try {
      await api.delete(`/api/effects/kept/${encodeURIComponent(c.id ?? c.name ?? '')}`, { actor: HUMAN })
    } catch (e) {
      toast(m.removeKeptFailed(why(e)))
      return
    }
    void refreshEffectCatalog()
  }
  /** One setting of a page effect, in one edit (no core call: a page's settings are plain values or keys). */
  const setSetting = (fx: PageEffect, name: string, value: SettingValue) => {
    const now = latest()
    const effects = now?.effects ?? []
    if (!now || !effects.some((e) => e.id === fx.id)) return
    write(now, effects.map((e) => (e.id === fx.id && isPageEffect(e) ? { ...e, settings: { ...e.settings, [name]: value } } : e)))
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
  const map = p.item.type === 'clip' ? clipSpeedMap(p.item) : null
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
          onClick={() => setMenu(menuAtAnchor(addRef.current!))}
        >
          {m.add}
        </button>
      </div>
      {asking === p.item.id && p.item.type === 'clip' && (
        <MakeLine
          label={m.describeHint}
          example={m.example}
          request={(what) => effectRequest(p.item as ClipItem, what)}
          onClose={() => {
            setAsking(null)
            addRef.current?.focus()
          }}
        />
      )}
      {list.length > 0 && (
        <ul className="fx-list" ref={listRef}>
          {list.map((fx, i) => {
            // A page effect (stage 3): its header's title (its file name until the catalog is read, or when it has
            // none), its settings from its header; a missing page or a header that fails says so under it.
            const preset = isPageEffect(fx) ? null : fx
            const page = isPageEffect(fx) ? fx : null
            const card = page ? cards?.get(page.effect) : undefined
            const roomKey = page ? `${dir ?? ''}\n${page.effect}` : ''
            if (page && card && !card.error) knownRows.set(roomKey, card.settings.length)
            // Not read yet: the rows it had last time (one before it was ever read), as empty rows of the same height.
            const room = page && !card && !fresh ? (knownRows.get(roomKey) ?? 1) : 0
            const name = preset ? m.name[preset.effect] : card && !card.error ? effectWords(card, lang).title : pageName(fx.effect)
            // Missing only by a read made for the effects as they are now (one being read again may not have it yet).
            const problem = !page ? null : card?.error !== undefined ? m.pageError : !card && fresh ? m.pageMissing : null
            const cls = ['fx-item', fx.on ? '' : 'is-off', over === fx.id ? 'is-over' : ''].filter(Boolean).join(' ')
            const openPageMenu = (at: MenuAt) => page && setPageMenu({ at, fx: page, title: name })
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
                <div
                  className="fx-head"
                  onContextMenu={(e) => {
                    if (!page) return
                    e.preventDefault()
                    openPageMenu({ x: e.clientX, y: e.clientY, back: e.currentTarget.querySelector<HTMLElement>('.fx-more') })
                  }}
                  // From the keyboard (Shift+F10, the menu key) on the card's handle, switch or buttons: at what has focus.
                  onKeyDown={(e) => {
                    if (!page || !isMenuKey(e)) return
                    e.preventDefault()
                    e.stopPropagation()
                    openPageMenu(menuAtElement(e.target as HTMLElement))
                  }}
                >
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
                  <input type="checkbox" role="switch" aria-label={m.on(name)} title={m.on(name)} checked={fx.on} disabled={p.held} onChange={() => write(p.item, list.map((x) => (x.id === fx.id ? { ...x, on: !x.on } : x)))} />
                  {page && (
                    // Its menu: Keep for every project (it changes no clip, so it does not wait for an agent).
                    <button
                      type="button"
                      className="fx-more"
                      aria-label={m.more(name)}
                      title={m.more(name)}
                      aria-haspopup="menu"
                      aria-expanded={pageMenu?.fx.id === fx.id}
                      onClick={(e) => openPageMenu(menuAtAnchor(e.currentTarget))}
                    >
                      <svg viewBox="0 0 16 16" aria-hidden="true">
                        <circle cx="3.5" cy="8" r="1.3" />
                        <circle cx="8" cy="8" r="1.3" />
                        <circle cx="12.5" cy="8" r="1.3" />
                      </svg>
                    </button>
                  )}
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
                {preset && presetRows(preset)}
                {page && problem && (
                  <p className="fx-problem" {...(card?.error ? { title: card.error } : {})}>
                    <span>{problem}</span>
                    <span className="fx-path">{page.effect}</span>
                  </p>
                )}
                {Array.from({ length: room }, (_, k) => (
                  <div key={k} className="prop-row fx-row-placeholder" aria-hidden="true" />
                ))}
                {page && card && !card.error && (
                  <PageEffectSettings
                    fx={page}
                    specs={card.settings}
                    label={effectWords(card, lang).label}
                    keyFrame={p.keyFrame}
                    range={p.range}
                    onItem={onClip}
                    playhead={p.playhead}
                    timelineOf={(f) => itemTimelineFrame(p.item, f)}
                    keyFrameNow={p.keyFrameNow}
                    edits={`${p.sequence} ${p.item.id} ${p.item.version}`}
                    held={p.held}
                    onJump={p.onJump}
                    onChange={(n, v) => setSetting(page, n, v)}
                  />
                )}
              </li>
            )
          })}
        </ul>
      )}
      <Leave>{menu && <ContextMenu at={menu} label={m.add} items={addItems()} onClose={() => setMenu(null)} />}</Leave>
      <Leave>
        {pageMenu && (
          <ContextMenu
            at={pageMenu.at}
            label={m.more(pageMenu.title)}
            items={[{ id: 'keep', label: m.keep, run: () => void keep(pageMenu.fx, pageMenu.title) }]}
            onClose={() => setPageMenu(null)}
          />
        )}
      </Leave>
      <Leave>
        {keptMenu && (
          <ContextMenu
            at={keptMenu.at}
            label={effectWords(keptMenu.card, lang).title}
            items={[{ id: 'remove', label: m.removeKept, danger: true, run: () => void removeKept(keptMenu.card) }]}
            onClose={() => setKeptMenu(null)}
          />
        )}
      </Leave>
    </>
  )

  /** Add effect's items: Built in (presets and built-in pages, by title), Kept, In this project, then Make with
   *  agent after a line. Until the catalog is read (or when it cannot be), the presets and one greyed line. */
  function addItems(): MenuItem[] {
    const byTitle = (a: MenuItem, b: MenuItem) => a.label.localeCompare(b.label, lang)
    const page = (c: EffectCard): MenuItem => ({ id: c.use, label: effectWords(c, lang).title, run: () => void addPage(c) })
    const builtIn: MenuItem[] = [
      ...PRESET_EFFECTS.map((k) => ({ id: k, label: m.name[k], run: () => void add(k) })),
      ...(catalog?.builtin ?? []).filter((c) => !c.error).map(page),
    ].sort(byTitle)
    const kept = (catalog?.kept ?? []).filter((c) => !c.error && !isCutCard(c)).map((c) => ({ ...page(c), onContext: (at: MenuAt) => setKeptMenu({ at, card: c }) })).sort(byTitle)
    const mine = catalog ? projectChoices(catalog).map(page).sort(byTitle) : []
    if (adjusts) return PRESET_EFFECTS.map((k) => ({ id: k, label: m.name[k], run: () => void add(k) }))
    const head = (items: MenuItem[], heading: string) => items.map((it, i) => (i === 0 ? { ...it, heading } : it))
    return [
      ...head(builtIn, m.builtIn),
      ...(catalog ? [] : [{ id: 'catalog', label: catalogError ? m.listFailed : m.loadingList, disabled: true, run: () => undefined }]),
      ...head(kept, m.kept),
      ...head(mine, m.inProject),
      { id: 'describe', label: m.describeNew, separatorBefore: true, run: () => setAsking(p.item.id) },
    ]
  }

  /** A preset's settings under its head. */
  function presetRows(fx: PresetEffect) {
    const s = pending[fx.id] ?? fx.settings
    const strength = STRENGTH_LIMITS[fx.effect]
    const lo = minFrames(fx.effect)
    // A clip with speed may never show the effect's start (null): it then says on which side of the clip it is.
    const startFrame = itemTimelineFrame(p.item, s.at)
    const start = startFrame === null ? null : timeCode(startFrame, p.fps)
    const before = reversed ? s.at > p.range.to : s.at < p.range.from
    return (
      <>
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
            <span className="prop-label" title={m.colour}>{m.colour}</span>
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
          <button type="button" title={m.moveToPlayheadHint} disabled={p.held || !onClip || s.at === p.keyFrame} onClick={() => set(fx, { at: p.keyFrame })}>
            {m.moveToPlayhead}
          </button>
        </div>
      </>
    )
  }
}

/** A page effect's name in the list: its file or folder name without `.html`. */
const pageName = (path: string) => (path.split('/').pop() ?? path).replace(/\.html$/i, '')
