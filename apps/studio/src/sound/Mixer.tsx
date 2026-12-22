// The mixer (stage 4 of the pro editor): a strip for every track that can be heard, and the master, which stays at the
// right end while the strips scroll. A strip has the track's own switches (the same as on its header), its place
// between left and right, its level and what it plays at. Order: sound tracks, then pictures that have sound.
import type { Track } from '@ovs/project'
import { useT } from '../i18n'
import type { Messages } from '../i18n'
import { agentBusy, useStudio } from '../store'
import { apply, Switch, SWITCH_ICON } from '../timeline/TrackHeaders'
import { lightInkOn } from '../timeline/draw'
import { nameIsTag, soundOff, trackTag } from '../timeline/rows'
import { switchDuck } from './ducking'
import { DbField, Fader, PanSlider } from './Fader'
import { dbText, heardTracks, masterOps, trackFaderOps } from './faders'
import { LevelBars } from './LevelBars'
import { Loudness } from './Loudness'
import { dragFader, useLive, type Faders } from './live'
import { useOrbBeside } from '../workspace/orbRoom'

export const MIXER_ICON = 'M6 4v6M6 14v6M12 4v10M12 18v2M18 4v3M18 11v9M4 12a2 2 0 1 0 4 0 2 2 0 1 0-4 0M10 16a2 2 0 1 0 4 0 2 2 0 1 0-4 0M16 9a2 2 0 1 0 4 0 2 2 0 1 0-4 0'

/** A level that steps down and comes back. */
export const DUCK_ICON = 'M3 7h4c3 0 2 10 5 10s2-10 5-10h4'

export const panText = (v: number, m: Messages): string => {
  const n = Math.round(Math.abs(v) * 100)
  return n === 0 ? m.sound.middle : v < 0 ? m.sound.toLeft(n) : m.sound.toRight(n)
}

/** The master's level now, for a meter over it: a track's meter reads the track, not the master. */
const beforeMaster = (): number => {
  const s = useStudio.getState()
  const live = useLive.getState().live
  const seq = s.sequences.get(s.currentSequence ?? '')
  return 10 ** (-((live?.sequence === seq?.id ? live?.master : undefined) ?? seq?.masterDb ?? 0) / 20)
}

function Strip({ sequence, track, tag, silent, held }: { sequence: string; track: Track; tag: string; silent: boolean; held: boolean }) {
  const m = useT()
  const tl = m.timeline
  const live = useLive((s) => (s.live?.sequence === sequence ? s.live.tracks[track.id] : undefined))
  const set = (patch: Faders) => apply(trackFaderOps(sequence, track.id, patch))
  const drag = (key: keyof Faders) => (v: number | undefined) => dragFader(sequence, track.id, v === undefined ? undefined : { [key]: v })
  const [db, pan] = [live?.volumeDb ?? track.volumeDb ?? 0, live?.pan ?? track.pan ?? 0]
  const audio = track.kind === 'audio'
  const locked = held || !!track.locked
  return (
    <div className={`snd-strip ${track.kind}${silent ? ' off' : ''}`} role="group" aria-label={tl.trackLabel(tag, track.name)} data-track={track.id}>
      <div className="snd-name" title={track.name}>
        <span className={`snd-tag ${track.kind}`} aria-hidden="true" style={track.color ? { background: track.color, color: lightInkOn(track.color) ? 'var(--tl-ink)' : 'var(--tl-ink-dark)' } : undefined}>
          {tag}
        </span>
        <span>{nameIsTag(track) ? tl.kind[track.kind] : track.name}</span>
      </div>
      <PanSlider label={m.sound.pan} value={track.pan ?? 0} held={locked} text={(v) => panText(v, m)} onDrag={drag('pan')} onDone={(v) => set({ pan: v })} />
      <span className="snd-pan-text">{panText(pan, m)}</span>
      <div className="snd-level">
        <Fader label={m.sound.volume} value={track.volumeDb ?? 0} held={locked} text={(v) => `${dbText(v)} dB`} onDrag={drag('volumeDb')} onDone={(v) => set({ volumeDb: v })} />
        <LevelBars track={track.id} times={beforeMaster} overLabel={m.sound.over} />
      </div>
      <DbField label={m.sound.volumeIn} value={db} held={locked} onDone={(v) => set({ volumeDb: v })} />
      <span className="snd-switches">
        <Switch
          icon={DUCK_ICON}
          on={!!track.duck}
          className="duck"
          label={track.duck ? m.sound.unduckTrack(track.name) : m.sound.duckTrack(track.name)}
          disabled={locked}
          onClick={() => {
            const s = useStudio.getState()
            const seq = s.sequences.get(sequence)
            if (seq) apply(switchDuck(s, seq, track))
          }}
        />
        {audio && <Switch icon={SWITCH_ICON.solo} on={!!track.solo} className="solo" label={track.solo ? tl.unsoloTrack(track.name) : tl.soloTrack(track.name)} disabled={held} onClick={() => apply(trackSwitch(sequence, track, 'solo'))} />}
        <Switch
          icon={audio ? SWITCH_ICON.speaker : SWITCH_ICON.eye}
          on={track.muted}
          struck={track.muted}
          className="shown"
          label={audio ? (track.muted ? tl.unmuteTrack(track.name) : tl.muteTrack(track.name)) : track.muted ? tl.showTrack(track.name) : tl.hideTrack(track.name)}
          disabled={held}
          onClick={() => apply(trackSwitch(sequence, track, 'muted'))}
        />
      </span>
    </div>
  )
}
const trackSwitch = (sequence: string, t: Track, key: 'solo' | 'muted') => [{ op: 'setTrack', sequence, track: t.id, patch: { [key]: !t[key] } } as const]

/** The timeline panel "Mixer". */
export function Mixer() {
  const m = useT()
  const project = useStudio((s) => s.project)
  const seq = useStudio((s) => s.sequences.get(s.currentSequence ?? ''))
  const held = useStudio(agentBusy)
  const live = useLive((s) => (s.live && s.live.sequence === seq?.id ? s.live.master : undefined))
  const box = useOrbBeside<HTMLDivElement>()
  if (!project || !seq) return null
  const strips = heardTracks(seq, project.assets)
  const set = (v: number) => apply(masterOps(seq.id, v))
  return (
    <div ref={box} className="snd-mixer" role="group" aria-label={m.sound.mixer} data-testid="mixer">
      <div className="snd-strips">
        {strips.map(({ track, index }) => (
          <Strip key={track.id} sequence={seq.id} track={track} tag={trackTag(seq.tracks, index)} silent={soundOff(seq.tracks, track)} held={held} />
        ))}
        {!strips.length && <p className="snd-none">{m.sound.nothing}</p>}
      </div>
      <div className="snd-strip master" role="group" aria-label={m.sound.master}>
        <div className="snd-name">{m.sound.master}</div>
        <div className="snd-level">
          <Fader label={m.sound.volume} value={seq.masterDb ?? 0} held={held} text={(v) => `${dbText(v)} dB`} onDrag={(v) => dragFader(seq.id, null, v === undefined ? undefined : { volumeDb: v })} onDone={set} />
          <LevelBars track={null} overLabel={m.sound.over} />
          <Scale />
        </div>
        <DbField label={m.sound.volumeIn} value={live ?? seq.masterDb ?? 0} held={held} onDone={set} />
      </div>
      <Loudness project={project} sequence={seq.id} />
    </div>
  )
}

const MARKS = [0, -6, -12, -20, -30, -45] as const
/** The numbers beside the master's meter, in dB below full scale. */
function Scale() {
  return (
    <span className="snd-scale" aria-hidden="true">
      {MARKS.map((db) => (
        <span key={db} style={{ bottom: `${((db + 60) / 60) ** 1.6 * 100}%` }}>
          {-db}
        </span>
      ))}
    </span>
  )
}
