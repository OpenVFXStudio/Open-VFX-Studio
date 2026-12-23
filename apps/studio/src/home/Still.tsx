// The wall of the home screen as a still page: the green screen or the project's picture keyed onto it, its name in large
// letters over it, and the film behind them. What the page shows where nothing can be drawn in 3D.
import { useEffect, useMemo, useState } from 'react'
import { useStudio } from '../store'
import { hangImage, type Hung } from './hang'
import { measureIn, nameFont, setName } from './name'

/** The room between the title bar and Continue, in px from the page's top left. */
export type Room = { width: number; height: number; top: number; foot: number }

/** Where the name stands in it. */
export function nameRoom(room: Room, first: boolean): { width: number; height: number; large: number } {
  const u = Math.min(room.width / 14.8, room.height / 10)
  return first
    ? { width: Math.min(9.6 * u, room.width * 0.68), height: Math.min((room.foot - room.top) * 0.84, 5.4 * u), large: Infinity }
    : { width: Math.min(9.4 * u, room.width * 0.64), height: Math.min(room.foot - room.top - 34, 3.7 * u), large: 1.12 * u }
}

export function StillWall({ room, name, picture, first }: { room: Room; name: string; picture: string | null; first: boolean }) {
  const lang = useStudio((s) => s.lang)
  const [hung, setHung] = useState<{ of: string; as: Hung } | null>(null)
  // The picture before stays until the new one is there.
  const [shown, setShown] = useState<string | null>(null)
  useEffect(() => {
    if (!picture) return setShown(null)
    let live = true
    const img = new Image()
    img.onload = () => {
      if (!live) return
      setHung({ of: picture, as: hangImage(img) })
      setShown(picture)
    }
    img.onerror = () => live && setShown(null)
    img.src = picture
    return () => {
      live = false
    }
  }, [picture])
  const font = nameFont(lang)
  const at = nameRoom(room, first)
  const set = useMemo(() => setName(name, at, at.large, measureIn(font)), [name, at.width, at.height, at.large, font]) // eslint-disable-line react-hooks/exhaustive-deps
  // The name stands low, so that the picture above it is free; before the first project it is the page's middle.
  const middle = first ? room.top + (room.foot - room.top) / 2 : room.foot - 14 - set.height / 2
  const as = hung && hung.of === shown ? hung.as : null
  const W = room.width
  const loop = { x: W / 2, y: first ? middle : Math.max(room.top + 0.17 * W, middle - 0.06 * W), a: Math.min(0.45 * W, set.width / 2 + 0.16 * W), b: Math.min(0.13 * W, (room.foot - room.top) / 2 - 0.03 * W) }
  return (
    <div className="home-wall" aria-hidden="true">
      {shown && <img className="home-picture" src={shown} alt="" draggable={false} style={as ? { filter: `brightness(${as.dim.toFixed(3)})${as.soft > 0.0002 ? ` blur(${(as.soft * room.height).toFixed(1)}px)` : ''}` } : undefined} />}
      {shown && <div className="home-shade" />}
      <svg className="home-film" width={W} height={room.height} style={{ '--film': `${0.066 * W}px` } as React.CSSProperties}>
        {[eight(loop)].map((d) => (
          <g key="film">
            <path className="body" d={d} />
            <path className="holes" d={d} />
            <path className="clear" d={d} />
          </g>
        ))}
      </svg>
      {set.lines.map((l, i) => (
        <span key={i} className="home-name" style={{ fontFamily: font, fontSize: l.size, top: middle - l.y, left: W / 2 }}>
          {l.text}
        </span>
      ))}
    </div>
  )
}

/** An 8 lying on its side. */
function eight({ x, y, a, b }: { x: number; y: number; a: number; b: number }): string {
  const n = 96
  return Array.from({ length: n }, (_, i) => {
    const t = (i / n) * Math.PI * 2
    return `${i ? 'L' : 'M'}${(x + a * Math.sin(t)).toFixed(1)} ${(y - b * Math.sin(2 * t)).toFixed(1)}`
  }).join('') + 'Z'
}
