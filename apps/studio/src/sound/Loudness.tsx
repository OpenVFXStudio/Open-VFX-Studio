// The loudness of the whole video, at the mixer's right end: a reading of the mix, and what the export makes of it.
import { exportLoudness, type Project } from '@ovs/project'
import { useT } from '../i18n'
import { agentBusy, useStudio } from '../store'
import { apply } from '../timeline/TrackHeaders'
import { dbText } from './faders'
import { loudnessOps, TARGETS, useLoudness } from './reading'

export function Loudness({ project, sequence }: { project: Project; sequence: string }) {
  const m = useT()
  const l = m.sound.loud
  const held = useStudio(agentBusy)
  const { reading, old, state, measure } = useLoudness(sequence)
  const target = exportLoudness(project.settings)
  const known = TARGETS.some(([, v]) => v === target)
  return (
    <div className="snd-loud" role="group" aria-label={l.title}>
      <div className="snd-name">{l.title}</div>
      <div className="snd-reading">
        <span className={old ? 'snd-lufs old' : 'snd-lufs'} title={old ? l.old : undefined} role="status">
          {state === 'measuring' ? l.measuring : state === 'failed' ? l.failed : !reading ? l.none : reading.lufs === null ? l.silent : `${dbText(reading.lufs)} LUFS`}
        </span>
        <button type="button" disabled={state === 'measuring'} title={l.measureHint} onClick={measure}>
          {reading || state === 'failed' ? l.again : l.measure}
        </button>
      </div>
      <span id="snd-target" className="snd-pan-text">
        {l.target}
      </span>
      <div role="radiogroup" aria-labelledby="snd-target" className="snd-targets">
        {TARGETS.map(([id, v]) => (
          <label key={id} className={v === target ? 'snd-target on' : 'snd-target'} title={v === null ? l.asMixedHint : `${v} LUFS`}>
            <input type="radio" name="snd-target" disabled={held} checked={v === target} onChange={() => apply(loudnessOps(v))} />
            {l.targets[id]}
          </label>
        ))}
      </div>
      {!known && <span className="snd-pan-text">{`${target} LUFS`}</span>}
    </div>
  )
}
