// Where the mixer and the meters stand until the new screen takes them (workspace/panels.tsx): the meters at the
// timeline's right end, the mixer under its tracks.
import type { ReactNode } from 'react'
import '../styles/sound.css'
import { Meters } from './Meters'
import { Mixer } from './Mixer'
import { useMixer } from './panel'

export function SoundPanels({ children }: { children: ReactNode }) {
  const open = useMixer((s) => s.open)
  return (
    <div className="snd-mount">
      <div className="snd-mount-main">
        {children}
        {open && (
          <div className="snd-mount-under">
            <Mixer />
          </div>
        )}
      </div>
      <Meters />
    </div>
  )
}
