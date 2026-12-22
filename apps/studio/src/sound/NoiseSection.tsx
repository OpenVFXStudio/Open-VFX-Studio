// The Sound tab's Noise section: what takes noise out of the selected clip's sound. "Hum and hiss" is a filter for steady
// noise; when the clip's noise is not steady it says which tool is for that.
import { toneOf } from '@ovs/project'
import { useEffect } from 'react'
import { useT } from '../i18n'
import { clipSoundRequest } from '../preview/player'
import { useSpeedMedia } from '../preview/Preview'
import { agentBusy, useStudio } from '../store'
import '../styles/noise.css'
import { useBefore } from './before'
import { useSoundClip, type SoundClip } from './inspected'
import { hearBefore, useNoiseStatus } from './noise'
import { Making, patchSound, Row } from './SoundSections'

export function NoiseSection() {
  const clip = useSoundClip()
  return clip && <Noise key={clip.item.id} clip={clip} />
}

function Noise({ clip }: { clip: SoundClip }) {
  const m = useT()
  const held = useStudio(agentBusy)
  const { denoise } = toneOf(clip.item.sound) ?? {}
  const set = !!denoise
  // The noise is measured when the sound is made: asked again then.
  const ask = clipSoundRequest(clip.project, clip.sequence, clip.item)
  const { state } = useSpeedMedia(ask?.request ?? null, ask?.version)
  const status = useNoiseStatus(clip, `${state} ${set}`)
  const before = useBefore((s) => s.item === clip.item.id)
  // Never left on for a clip that is not looked at, or that has no noise tool.
  useEffect(() => () => hearBefore(null), [])
  useEffect(() => {
    if (!set) hearBefore(null)
  }, [set])
  return (
    <div className="snd-tools">
      <div className="noise-tool">
        <Row clip={clip} field="denoise" label={m.sound.field.denoise} held={held} />
        <p className="snd-note">{denoise && status?.unsteady ? m.noise.unsteady : m.noise.humHint}</p>
      </div>
      {set && (
        <div className="noise-actions">
          <button type="button" className={before ? 'prop-toggle on' : 'prop-toggle'} aria-pressed={before} title={m.noise.beforeHint} onClick={() => hearBefore(before ? null : clip.item.id)}>
            {m.noise.before}
          </button>
          <button type="button" className="snd-reset" disabled={held} onClick={() => patchSound(clip, { denoise: 0 })}>
            {m.sound.reset}
          </button>
        </div>
      )}
      {set && <Making clip={clip} />}
    </div>
  )
}
