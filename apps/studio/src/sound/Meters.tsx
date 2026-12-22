// The master's level at the timeline's right end, always there; a click opens the mixer.
import { useT } from '../i18n'
import { tooltip } from '../timeline/commands'
import { LevelBars } from './LevelBars'
import { toggleMixer, useMixer } from './panel'

/** The timeline panel "Level". */
export function Meters() {
  const m = useT()
  const open = useMixer((s) => s.open)
  return (
    <div className="snd-meters" data-testid="level-meters">
      <LevelBars track={null} overLabel={m.sound.over} />
      <button type="button" className="snd-open" aria-label={m.commands.mixer} aria-pressed={open} title={tooltip('mixer', m)} onClick={toggleMixer} />
    </div>
  )
}
