// The Sound tab's sections for the selected clip: where it is heard (pan), its tone (three bands) and what helps a voice.
// None of them takes keys. The bands and the voice tools are made into a file by the core (`/api/speed/sound`); a
// section asks for it as soon as a setting changes and says so until it is there.
import { DUCK_BY, DUCK_FADE, TONE_FIELDS, toneOf, type ClipSound, type Duck, type Op, type Tone } from '@ovs/project'
import type { ReactNode } from 'react'
import { useT } from '../i18n'
import { KeyedRow } from '../panels/KeyedRow'
import { clipSoundRequest } from '../preview/player'
import { useSpeedMedia } from '../preview/Preview'
import { agentBusy, useStudio } from '../store'
import '../styles/sound.css'
import { lightInkOn } from '../timeline/draw'
import { nameIsTag, trackName, trackTag } from '../timeline/rows'
import { beatsOf, markedBeats, useBeats } from './beats'
import { duckedBy, duckOps, switchDuck } from './ducking'
import { OnlyThis } from '../workspace/OnlyThis'
import { differs, othersOf, setItemOp, togetherOps, type Change } from '../workspace/together'
import { useSoundClip, type SoundClip } from './inspected'

type Field = Exclude<keyof ClipSound, 'oneVoice'>
const BANDS = ['low', 'mid', 'high'] as const
const VOICE = ['even', 'clarity'] as const

type SoundPatch = Partial<Record<Field, number>> & { oneVoice?: true | null }
export const patchSound = ({ sequence, item }: SoundClip, sound: SoundPatch | null) => void useStudio.getState().applyLocal([setItemOp(sequence.id, item, { sound })])

const othersHeard = (id: string) => othersOf(useStudio.getState(), id, (c) => c.sound)
/** One of its numbers, on the other chosen clips that are heard too. */
const turnSound = ({ sequence, item }: SoundClip, sound: SoundPatch, change: Change) => void useStudio.getState().applyLocal(togetherOps(sequence.id, item, { sound }, change, othersHeard(item.id)))
/** Takes these off it and off the other chosen ones, where they are set. */
export const clearSound = ({ sequence, item }: SoundClip, fields: readonly Field[]) =>
  void useStudio.getState().applyLocal(
    [item, ...othersHeard(item.id).map((c) => c.item)].flatMap((i) => {
      const had = i.type === 'clip' ? fields.filter((k) => i.sound?.[k]) : []
      return had.length ? [setItemOp(sequence.id, i, { sound: { ...Object.fromEntries(had.map((k) => [k, 0])), ...(had.includes('clean') ? { oneVoice: null } : {}) } })] : []
    }),
  )

/** The ops that give every other clip of the track with sound the tone of `item`, off settings too; each keeps its pan. */
export function toneOnTrackOps({ project, sequence, track, item }: SoundClip): Op[] {
  const tone = toneOf(item.sound) ?? {}
  const same = (t: Tone | undefined) => TONE_FIELDS.every((k) => (t?.[k] ?? 0) === (tone[k] ?? 0))
  const sound = Object.fromEntries(TONE_FIELDS.map((k) => [k, tone[k] ?? 0]))
  return track.items.flatMap((i): Op[] =>
    i.type === 'clip' && i.id !== item.id && project.assets[i.asset]?.hasAudio && !same(toneOf(i.sound))
      ? [{ op: 'setItem', sequence: sequence.id, item: i.id, patch: { sound }, expect: i.version } as Op]
      : [],
  )
}

export function Row({ clip, field, label, held }: { clip: SoundClip; field: Field; label: string; held: boolean }) {
  const m = useT()
  // Remove noise is one clip's: its sound is made by a model first.
  const others = field === 'clean' ? [] : othersHeard(clip.item.id)
  const value = clip.item.sound?.[field] ?? 0
  const shape =
    field === 'pan' ? { min: -100, max: 100, step: 1, factor: 100 } : field === 'low' || field === 'mid' || field === 'high' ? { min: -12, max: 12, step: 0.5, unit: m.properties.unit.db } : { min: 0, max: 100, step: 1, factor: 100, unit: m.properties.unit.percent }
  return (
    <KeyedRow
      id={field}
      label={label}
      keyed={value}
      mixed={others.length > 0 && differs(value, others, 'sound', field, 0)}
      keyFrame={0}
      range={{ from: 0, to: 0 }}
      onItem
      keys={false}
      held={held}
      onChange={(v, change) => typeof v === 'number' && (field === 'clean' ? patchSound(clip, { [field]: v }) : turnSound(clip, { [field]: v }, change))}
      onJump={() => {}}
      {...shape}
    />
  )
}

/** What the sound being made is at (said once, by the first section with a setting): the clip is heard without these settings until it is there. */
export function Making({ clip }: { clip: SoundClip }) {
  const m = useT()
  const ask = clipSoundRequest(clip.project, clip.sequence, clip.item)
  const { state } = useSpeedMedia(ask?.request ?? null, ask?.version)
  if (state !== 'making' && state !== 'unavailable') return null
  return (
    <p className="snd-note" role="status">
      {state === 'making' ? m.sound.making : m.sound.notMade}
    </p>
  )
}

/** Left to right. */
export function PanSection() {
  const m = useT()
  const clip = useSoundClip()
  const held = useStudio(agentBusy)
  return clip && <Row key={clip.item.id} clip={clip} field="pan" label={m.sound.pan} held={held} />
}

function Tools({ fields, making, children }: { fields: readonly (typeof TONE_FIELDS)[number][]; making(t: Tone): boolean; children?: ReactNode }) {
  const m = useT()
  const clip = useSoundClip()
  const held = useStudio(agentBusy)
  if (!clip) return null
  const tone = toneOf(clip.item.sound) ?? {}
  const set = fields.some((k) => tone[k] || othersHeard(clip.item.id).some((c) => c.item.type === 'clip' && c.item.sound?.[k]))
  return (
    <div className="snd-tools" key={clip.item.id}>
      {fields.map((k) => (
        <Row key={k} clip={clip} field={k} label={m.sound.field[k]} held={held} />
      ))}
      {set && (
        <button type="button" className="snd-reset" disabled={held} onClick={() => clearSound(clip, fields)}>
          {m.sound.reset}
        </button>
      )}
      {children}
      {making(tone) && <Making clip={clip} />}
    </div>
  )
}

/** The clip's track steps back while others speak: how far, how fast and for which tracks. It is the track's, so it is the
 *  same for every clip on it. */
export function DuckSection() {
  const m = useT()
  const clip = useSoundClip()
  const held = useStudio(agentBusy) || !!clip?.track.locked
  if (!clip) return null
  const { project, sequence, track } = clip
  const { duck } = track
  const set = (next: Duck | null) => void useStudio.getState().applyLocal(duckOps(sequence.id, track.id, next))
  const others = duckedBy(sequence, project.assets, track.id)
  const on = new Set(duck?.under ?? others.filter((t) => !t.duck).map((t) => t.id))
  const number = (id: 'by' | 'fade', label: string, unit: string, { min, max }: { min: number; max: number }, step: number) =>
    duck && <KeyedRow id={`duck-${id}`} label={label} keyed={duck[id]} keyFrame={0} range={{ from: 0, to: 0 }} onItem keys={false} held={held} onChange={(v) => typeof v === 'number' && set({ ...duck, [id]: v })} onJump={() => {}} min={min} max={max} step={step} unit={unit} />
  return (
    <div className="snd-tools" key={track.id}>
      <label className="snd-check">
        <input type="checkbox" role="switch" checked={!!duck} disabled={held || (!duck && !others.length)} onChange={() => void useStudio.getState().applyLocal(switchDuck({ project }, sequence, track))} />
        {m.sound.duckOn}
      </label>
      {!duck && <p className="snd-note">{others.length ? m.sound.duckHint : m.sound.duckAlone}</p>}
      {number('by', m.sound.duckBy, m.properties.unit.db, DUCK_BY, 0.5)}
      {number('fade', m.sound.duckFade, m.sound.seconds, DUCK_FADE, 0.05)}
      {duck && (
        <fieldset className="snd-under">
          <legend>{m.sound.duckUnder}</legend>
          {others.map((t) => (
            <label key={t.id} className="snd-check" title={trackName(t, m)}>
              <input
                type="checkbox"
                checked={on.has(t.id)}
                disabled={held || (on.size === 1 && on.has(t.id))}
                onChange={() => set({ ...duck, under: others.map((o) => o.id).filter((id) => on.has(id) !== (id === t.id)) })}
              />
              <span className={`snd-tag ${t.kind}`} aria-hidden="true" style={t.color ? { background: t.color, color: lightInkOn(t.color) ? 'var(--tl-ink)' : 'var(--tl-ink-dark)' } : undefined}>
                {trackTag(sequence.tracks, sequence.tracks.indexOf(t))}
              </span>
              <span>{nameIsTag(t) ? m.timeline.kind[t.kind] : trackName(t, m)}</span>
            </label>
          ))}
        </fieldset>
      )}
    </div>
  )
}

/** The beats of a music clip, marked on it to catch on. */
export function BeatSection() {
  const m = useT()
  const clip = useSoundClip()
  const held = useStudio(agentBusy) || !!clip?.track.locked
  useBeats((s) => s.found)
  if (!clip) return null
  const { item, sequence } = clip
  const found = item.beats ? beatsOf(item.asset) : undefined
  const text = !item.beats ? m.sound.beatsHint : found === undefined || found === 'finding' ? m.sound.findingBeats : found?.beats.length ? m.sound.beatsFound(Math.round(found.bpm), markedBeats(item).length) : m.sound.noBeats
  return (
    <div className="snd-tools" key={item.id}>
      <OnlyThis of="sound" />
      <label className="snd-check">
        <input
          type="checkbox"
          role="switch"
          checked={!!item.beats}
          disabled={held}
          onChange={() => void useStudio.getState().applyLocal([{ op: 'setItem', sequence: sequence.id, item: item.id, patch: { beats: !item.beats }, expect: item.version } as Op])}
        />
        {m.sound.beatsOn}
      </label>
      <p className="snd-note" role={item.beats ? 'status' : undefined}>
        {text}
      </p>
    </div>
  )
}

const noisy = (t: Tone) => !!t.denoise || !!t.clean // the Noise section says it
const banded = (t: Tone) => BANDS.some((k) => t[k])

/** Bass, middle and treble. */
export function ToneSection() {
  return <Tools fields={BANDS} making={(t) => !noisy(t) && banded(t)} />
}

/** Even and clear; and the same for every clip of the track (one speaker, many cuts). */
export function VoiceSection() {
  const m = useT()
  const clip = useSoundClip()
  const held = useStudio(agentBusy)
  if (!clip) return null
  const others = toneOnTrackOps(clip)
  return (
    <Tools fields={VOICE} making={(t) => !noisy(t) && !banded(t) && VOICE.some((k) => t[k])}>
      {others.length > 0 && (
        <button type="button" className="snd-all" title={m.sound.sameOnTrackHint} disabled={held} onClick={() => void useStudio.getState().applyLocal(others)}>
          {m.sound.sameOnTrack}
        </button>
      )}
    </Tools>
  )
}
