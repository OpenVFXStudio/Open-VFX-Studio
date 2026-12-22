// The Sound tab's sections for the selected clip: where it is heard (pan), its tone (three bands) and what helps a voice.
// None of them takes keys. The bands and the voice tools are made into a file by the core (`/api/speed/sound`); a
// section asks for it as soon as a setting changes and says so until it is there.
import { TONE_FIELDS, toneOf, type ClipSound, type Op, type Tone } from '@ovs/project'
import { useT } from '../i18n'
import { KeyedRow } from '../panels/KeyedRow'
import { clipSoundRequest } from '../preview/player'
import { useSpeedMedia } from '../preview/Preview'
import { agentBusy, useStudio } from '../store'
import '../styles/sound.css'
import { useSoundClip, type SoundClip } from './inspected'

type Field = keyof ClipSound
const BANDS = ['low', 'mid', 'high'] as const
const VOICE = ['even', 'clarity', 'denoise'] as const

const patchSound = ({ sequence, item }: SoundClip, sound: Partial<Record<Field, number>> | null) =>
  void useStudio.getState().applyLocal([{ op: 'setItem', sequence: sequence.id, item: item.id, patch: { sound }, expect: item.version } as Op])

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

function Row({ clip, field, label, held }: { clip: SoundClip; field: Field; label: string; held: boolean }) {
  const m = useT()
  const shape =
    field === 'pan' ? { min: -100, max: 100, step: 1, factor: 100 } : field === 'low' || field === 'mid' || field === 'high' ? { min: -12, max: 12, step: 0.5, unit: m.properties.unit.db } : { min: 0, max: 100, step: 1, factor: 100, unit: m.properties.unit.percent }
  return (
    <KeyedRow
      id={field}
      label={label}
      keyed={clip.item.sound?.[field] ?? 0}
      keyFrame={0}
      range={{ from: 0, to: 0 }}
      onItem
      keys={false}
      held={held}
      onChange={(v) => typeof v === 'number' && patchSound(clip, { [field]: v })}
      onJump={() => {}}
      {...shape}
    />
  )
}

/** What the sound being made is at: the clip is heard without these settings until it is there. */
function Making({ clip }: { clip: SoundClip }) {
  const m = useT()
  const ask = clipSoundRequest(clip.project, clip.sequence.id, clip.item)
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

function Tools({ fields, making }: { fields: readonly (keyof Tone)[]; making(t: Tone): boolean }) {
  const m = useT()
  const clip = useSoundClip()
  const held = useStudio(agentBusy)
  if (!clip) return null
  const tone = toneOf(clip.item.sound) ?? {}
  const set = fields.some((k) => tone[k])
  return (
    <div className="snd-tools" key={clip.item.id}>
      {fields.map((k) => (
        <Row key={k} clip={clip} field={k} label={m.sound.field[k]} held={held} />
      ))}
      {set && (
        <button type="button" className="snd-reset" disabled={held} onClick={() => patchSound(clip, Object.fromEntries(fields.map((k) => [k, 0])))}>
          {m.sound.reset}
        </button>
      )}
      {making(tone) && <Making clip={clip} />}
    </div>
  )
}

const banded = (t: Tone) => BANDS.some((k) => t[k])

/** Bass, middle and treble. */
export function ToneSection() {
  return <Tools fields={BANDS} making={banded} />
}

/** Even, clear, without noise; and the same for every clip of the track (one speaker, many cuts). */
export function VoiceSection() {
  const m = useT()
  const clip = useSoundClip()
  const held = useStudio(agentBusy)
  if (!clip) return null
  const others = toneOnTrackOps(clip)
  return (
    <>
      <Tools fields={VOICE} making={(t) => !banded(t) && VOICE.some((k) => t[k])} />
      {others.length > 0 && (
        <button type="button" className="snd-all" title={m.sound.sameOnTrackHint} disabled={held} onClick={() => void useStudio.getState().applyLocal(others)}>
          {m.sound.sameOnTrack}
        </button>
      )}
    </>
  )
}
