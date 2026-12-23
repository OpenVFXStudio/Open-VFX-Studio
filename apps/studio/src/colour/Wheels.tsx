// Lift, gamma and gain (pro editor, stage 4): a wheel each. The puck pushes the dark end, the middle or the bright end
// toward a colour, the slider under it moves all three channels, and the three numbers say it exactly. The preview
// follows while a control moves; letting go is one edit. Keys sit on the whole wheel.
import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from 'react'
import { CHANNELS, WHEELS, type Wheel } from '@ovs/project/grade'
import { isKeyed, keyFrames } from '@ovs/project/keys'
import { useT } from '../i18n'
import { typedNumber } from '../i18n/format'
import { toggleKey } from '../keyed'
import { differs } from '../workspace/together'
import { anyHas, colours, useColourClip, type ColourTools } from './clip'
import { clearPatch, puckOf, tidy, valuesOf, wheelAt, wheelKeys, wheelPatch, type ColorPatch, type Rgb } from './edit'
import { useDropWhenHeld } from '../ui/half'
import { endDraft, showDraft } from './live'
import { ResetButton } from './ResetButton'
import '../styles/colour.css'

export function ColourWheels() {
  const c = useColourClip()
  if (!c) return null
  return (
    <div className="colour-wheels">
      {WHEELS.map((w) => (
        <WheelColumn key={`${c.item.id} ${w}`} wheel={w} clip={c} />
      ))}
    </div>
  )
}

/** The size of a step with the arrow keys: a hundredth of the way to the rim, ten with Shift. */
const STEP = 0.01

function WheelColumn({ wheel, clip: c }: { wheel: Wheel; clip: ColourTools }) {
  const m = useT()
  const name = m.colour[wheel]
  const keys = wheelKeys(wheel)
  const color = c.item.color
  const keyed = keys.some((k) => color?.[k] !== undefined && isKeyed(color[k]!))
  const locked = c.held || (keyed && !c.onItem)
  // The numbers while a control moves, and the key time they began at (the playhead may run on).
  const [draft, setDraftState] = useState<Rgb | null>(null)
  const moving = useRef<{ at: number; v: Rgb } | null>(null)
  const v = draft ?? wheelAt(color, wheel, c.keyFrame)
  const puck = puckOf(v)

  const move = (next: Rgb) => {
    moving.current = { at: moving.current?.at ?? c.keyFrame, v: next }
    setDraftState(next)
    showDraft(c.item.id, Object.fromEntries(keys.map((k, i) => [k, next[i]!])))
  }
  const drop = () => {
    moving.current = null
    setDraftState(null)
    endDraft()
  }
  // Dragged: the others move by the same amount.
  const commit = (next?: Rgb, key?: string) => {
    const now = next ? { at: moving.current?.at ?? c.keyFrame, v: next } : moving.current
    if (now && !locked) c.send(wheelPatch(color, Object.fromEntries(keys.map((k, i) => [k, now.v[i]!])), now.at), { f: now.at, how: 'by' }, key)
    drop()
  }
  // An agent starting drops the half-made change; so does leaving.
  useDropWhenHeld(
    locked,
    () => moving.current !== null,
    () => moving.current && drop(),
  )
  useEffect(
    () => () => {
      if (moving.current) endDraft()
    },
    [],
  )

  // The puck goes as far as the pointer does (a fifth of it with Shift), from wherever the wheel is grabbed.
  const grab = useRef<{ x: number; y: number; px: number; py: number; r: number; level: number } | null>(null)
  const down = (e: PointerEvent<HTMLDivElement>) => {
    if (locked || e.button !== 0) return
    e.currentTarget.setPointerCapture?.(e.pointerId)
    grab.current = { x: puck.x, y: puck.y, px: e.clientX, py: e.clientY, r: Math.max(1, e.currentTarget.getBoundingClientRect().width / 2), level: puck.level }
  }
  const drag = (e: PointerEvent<HTMLDivElement>) => {
    const g = grab.current
    if (!g) return
    const k = (e.shiftKey ? 0.2 : 1) / g.r
    g.x += (e.clientX - g.px) * k
    g.y -= (e.clientY - g.py) * k
    const r = Math.max(1, Math.hypot(g.x, g.y))
    g.x /= r
    g.y /= r
    g.px = e.clientX
    g.py = e.clientY
    move(valuesOf(g.x, g.y, g.level))
  }
  const up = () => {
    if (!grab.current) return
    grab.current = null
    commit()
  }
  const arrows = (e: KeyboardEvent<HTMLDivElement>) => {
    const by = STEP * (e.shiftKey ? 10 : 1)
    const d = { ArrowLeft: [-by, 0], ArrowRight: [by, 0], ArrowUp: [0, by], ArrowDown: [0, -by] }[e.key]
    if (d) {
      e.preventDefault()
      e.stopPropagation()
      if (!locked) commit(valuesOf(puck.x + d[0]!, puck.y + d[1]!, puck.level), wheel)
    } else if (e.key === 'Escape' && grab.current) {
      e.stopPropagation()
      grab.current = null
      drop()
    }
  }
  const level = (n: number): Rgb => v.map((x) => tidy(x + n - puck.level)) as Rgb

  // A key is on all three numbers at once.
  const frames = [...new Set(keys.flatMap((k) => (color?.[k] !== undefined ? keyFrames(color[k]!) : [])))]
  const keyHere = keyed && frames.includes(c.keyFrame)
  const shown = frames
    .map((f) => ({ f, t: c.timelineOf(f) }))
    .filter((k): k is { f: number; t: number } => k.t !== null)
    .sort((a, b) => a.t - b.t)
  const previous = shown.filter((k) => k.t < c.playhead).at(-1)
  const next = shown.find((k) => k.t > c.playhead)
  const key = () => {
    const patch: ColorPatch = {}
    for (const k of keys) {
      const cur = color?.[k] ?? 0
      const has = isKeyed(cur) && cur.keys.some((x) => x.f === c.keyFrame)
      if (has !== keyHere) continue
      const to = toggleKey(cur, c.keyFrame)
      patch[k] = to === 0 ? null : to
    }
    c.send(patch, { how: 'key' })
  }
  const neutral = !anyHas(c, keys)
  const typed = (i: number, n: number) => c.send(wheelPatch(color, { [keys[i]!]: tidy(n) }, c.keyFrame, c.others.length > 0))
  const mixed = keys.map((k, i) => differs(v[i]!, c.others, 'color', k, c.playhead))

  return (
    <div className="colour-wheel" role="group" aria-label={name} data-testid={`wheel-${wheel}`}>
      <div className="colour-wheel-head">
        <span title={m.colour.wheelWhat[wheel]}>{name}</span>
        <ResetButton label={m.colour.resetOne(name)} disabled={c.held || neutral} onClick={() => c.send(clearPatch(color, keys, colours(c)), { how: 'clear' })} />
      </div>
      <div
        className={locked ? 'colour-disc off' : 'colour-disc'}
        data-testid={`wheel-${wheel}-disc`}
        role="slider"
        tabIndex={locked ? -1 : 0}
        aria-disabled={locked}
        aria-label={m.colour.tint(name)}
        aria-valuemin={-1}
        aria-valuemax={1}
        aria-valuenow={Math.round(puck.level * 100) / 100}
        aria-valuetext={m.colour.rgb(v[0].toFixed(2), v[1].toFixed(2), v[2].toFixed(2))}
        title={m.colour.discHelp}
        onPointerDown={down}
        onPointerMove={drag}
        onPointerUp={up}
        onPointerCancel={up}
        onDoubleClick={() => {
          if (!locked) commit([tidy(puck.level), tidy(puck.level), tidy(puck.level)])
        }}
        onKeyDown={arrows}
      >
        <span className="colour-puck" style={{ left: `${50 + puck.x * 50}%`, top: `${50 - puck.y * 50}%` }} />
      </div>
      <input
        type="range"
        className="colour-level"
        data-testid={`wheel-${wheel}-level`}
        aria-label={m.colour.level(name)}
        title={m.colour.level(name)}
        min={-1}
        max={1}
        step={0.01}
        value={puck.level}
        disabled={locked}
        onChange={(e) => move(level(Number(e.target.value)))}
        onPointerUp={() => commit()}
        onKeyUp={() => moving.current && commit()}
        onBlur={() => moving.current && commit()}
        onDoubleClick={() => commit(level(0))}
      />
      <div className="colour-numbers">
        {CHANNELS.map((ch, i) => (
          <NumberField key={ch} channel={ch} label={`${name} ${m.colour.channel[ch]}`} testid={`wheel-${wheel}-${ch}`} value={v[i]!} mixed={mixed[i]! && !draft} disabled={locked} onChange={(n) => typed(i, n)} />
        ))}
      </div>
      <div className="prop-keys colour-keys">
        <button type="button" className="key-step" aria-label={m.properties.previousKey(name)} title={m.properties.previousKey(name)} disabled={!previous} onClick={() => previous && c.jump(previous.f)}>
          ‹
        </button>
        <button
          type="button"
          className="key-diamond"
          data-testid={`wheel-${wheel}-key`}
          aria-pressed={keyHere}
          aria-label={keyHere ? m.properties.removeKey(name) : m.properties.addKey(name)}
          title={keyHere ? m.properties.removeKey(name) : m.properties.addKey(name)}
          disabled={c.held || !c.onItem}
          onClick={key}
        >
          <svg viewBox="0 0 12 12" aria-hidden="true">
            <path d="M6 1.5L10.5 6 6 10.5 1.5 6z" />
          </svg>
        </button>
        <button type="button" className="key-step" aria-label={m.properties.nextKey(name)} title={m.properties.nextKey(name)} disabled={!next} onClick={() => next && c.jump(next.f)}>
          ›
        </button>
      </div>
    </div>
  )
}

/** One channel's number, typed. */
function NumberField({ channel, label, testid, value, mixed, disabled, onChange }: { channel: string; label: string; testid: string; value: number; mixed: boolean; disabled: boolean; onChange(n: number): void }) {
  const [text, setText] = useState<string | null>(null)
  const typed = useRef<string | null>(null)
  const set = (t: string | null) => {
    typed.current = t
    setText(t)
  }
  const done = () => {
    const t = typed.current
    set(null)
    const n = typedNumber(t ?? '')
    if (Number.isFinite(n)) onChange(n)
  }
  useDropWhenHeld(
    disabled,
    () => typed.current !== null,
    () => set(null),
  )
  const shown = value.toFixed(2)
  return (
    <label className={`colour-number ch-${channel}`}>
      <span aria-hidden="true">{channel}</span>
      <input
        type="text"
        inputMode="decimal"
        aria-label={label}
        data-testid={testid}
        value={text ?? (mixed ? '' : Number(shown) === 0 ? '0.00' : shown)}
        placeholder={mixed ? '–' : undefined}
        disabled={disabled}
        onChange={(e) => set(e.target.value)}
        onBlur={done}
        onKeyDown={(e) => {
          if (e.key === 'Enter') done()
          else if (e.key === 'Escape' && text !== null) {
            set(null)
            e.stopPropagation()
          }
        }}
      />
    </label>
  )
}
