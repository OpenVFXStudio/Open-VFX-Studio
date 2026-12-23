// Over the preview while the one who stays in the frame is pointed at: the clip's whole picture as it is in its file, since
// they may stand outside the frame.
import { useEffect, useState } from 'react'
import { itemEnd } from '@ovs/project'
import { getMediaToken } from '../api'
import { cutItem } from '../cut/state'
import { useT } from '../i18n'
import { useStudio } from '../store'
import { PointAt } from './PointAt'
import { keepThis, useReframe } from './reframe'
import '../styles/track.css'

/** How long the playhead rests before its picture is asked for, in ms. */
const RESTS_MS = 120

export function ReframePoint() {
  const pointing = useReframe((s) => s.pointing)
  return pointing ? <Whole key={pointing.item} item={pointing.item} /> : null
}

function Whole({ item }: { item: string }) {
  const m = useT()
  useStudio((s) => s.sequences)
  useStudio((s) => s.selection)
  const playhead = useStudio((s) => s.playhead)
  const busy = useStudio((s) => s.controlEdit !== null || s.vfxPick !== null)
  const [frame, setFrame] = useState(playhead)
  const [mt, setMt] = useState<string | null>(null)
  /** The picture that is shown: its frame, and its shape. */
  const [shown, setShown] = useState<{ frame: number; shape: number } | null>(null)
  const f = cutItem(useStudio.getState())
  const here = f?.item.id === item && !busy
  const inside = here && playhead >= f.item.start && playhead < itemEnd(f.item)
  useEffect(() => void getMediaToken().then(setMt).catch(() => undefined), [])
  useEffect(() => {
    if (!here) useReframe.setState({ pointing: null })
  }, [here])
  useEffect(() => {
    if (!inside) return
    const later = setTimeout(() => setFrame(playhead), RESTS_MS)
    return () => clearTimeout(later)
  }, [playhead, inside])
  if (!here || !mt) return null
  const src = `/media/source-frame?item=${encodeURIComponent(item)}&sequence=${encodeURIComponent(f.seq.id)}&at=${frame}&mt=${encodeURIComponent(mt)}`
  return (
    <div className="reframe-whole">
      <div className="reframe-picture" style={shown ? { aspectRatio: shown.shape, width: `min(100cqw, calc(100cqh * ${shown.shape}))` } : { width: '100%', height: '100%' }}>
        <img
          src={src}
          alt=""
          draggable={false}
          onLoad={(e) => {
            const i = e.currentTarget
            setShown({ frame, shape: i.naturalWidth / (i.naturalHeight || 1) || 16 / 9 })
          }}
        />
        {/* Taken from the frame that is seen, wherever the playhead went since. */}
        <PointAt testId="reframe-point" says={m.reframe.pointing} onPlace={(at) => shown && void keepThis(at, shown.frame)} onEscape={() => useReframe.setState({ pointing: null })} />
      </div>
    </div>
  )
}
