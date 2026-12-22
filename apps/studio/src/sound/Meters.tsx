// The master's level at the timeline's right end, always there; a click opens the mixer.
import { useT } from '../i18n'
import { tooltip } from '../timeline/commands'
import { LevelBars } from './LevelBars'
import { useOrbRoom } from '../workspace/orbRoom'
import { toggleTimelinePanel, useWorkspace } from '../workspace/state'

export const METERS_ICON = 'M8 20V9M16 20V5'

/** The timeline panel "Level". */
export function Meters() {
  const m = useT()
  const open = useWorkspace((s) => s.under === 'mixer')
  const ref = useOrbRoom<HTMLDivElement>()
  return (
    <div ref={ref} className="snd-meters" data-testid="level-meters">
      <LevelBars track={null} overLabel={m.sound.over} />
      <button type="button" className="snd-open" aria-label={m.commands.mixer} aria-pressed={open} title={tooltip('mixer', m)} onClick={() => toggleTimelinePanel('mixer')} />
    </div>
  )
}
