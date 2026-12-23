// On the preview while something to follow is pointed at.
import { useEffect } from 'react'
import { itemEnd } from '@ovs/project'
import { cutItem } from '../cut/state'
import { useT } from '../i18n'
import { useStudio } from '../store'
import { follow, useFollow } from './follow'
import { PointAt } from './PointAt'

export function FollowPoint() {
  const m = useT()
  const pointing = useFollow((s) => s.pointing)
  useStudio((s) => s.sequences)
  useStudio((s) => s.selection)
  const playhead = useStudio((s) => s.playhead)
  const busy = useStudio((s) => s.controlEdit !== null || s.vfxPick !== null)
  const f = cutItem(useStudio.getState())
  const id = f?.item.id
  // It is for the item it was taken up for.
  useEffect(() => {
    if (pointing && pointing.target.item !== id) useFollow.setState({ pointing: null })
  }, [pointing, id])
  if (!pointing || !f || busy || pointing.target.item !== id || playhead < f.item.start || playhead >= itemEnd(f.item)) return null
  return <PointAt testId="follow-point" says={m.track.follow.point} onPlace={(at) => void follow(pointing.target, pointing.method, at)} onEscape={() => useFollow.setState({ pointing: null })} />
}
