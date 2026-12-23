// The wall of the home screen as a still page: the green screen or the project's picture keyed onto it, its name in large
// letters over it, and the film behind them. What the page shows where nothing may move, or nothing can be drawn (stage/).
import { useEffect, useMemo, useRef, useState } from 'react'
import { useStudio } from '../store'
import { wordPath } from './glyphs'
import { hangImage, type Hung } from './hang'
import { nameIn } from './opening'
import { placesIn, type Room } from './place'

export function StillWall({ room, name, picture, first, onHung }: { room: Room; name: string; picture: string | null; first: boolean; onHung?: () => void }) {
  const lang = useStudio((s) => s.lang)
  const [hung, setHung] = useState<{ of: string; as: Hung } | null>(null)
  const told = useRef(onHung)
  told.current = onHung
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
      told.current?.()
    }
    img.onerror = () => {
      if (!live) return
      setShown(null)
      told.current?.()
    }
    img.src = picture
    return () => {
      live = false
    }
  }, [picture])
  const { loop, middle: loopAt } = placesIn(room, first)
  const { font, block, middle, ...set } = useMemo(() => nameIn(room, first, lang, name), [room, first, lang, name])
  const as = hung && hung.of === shown ? hung.as : null
  const W = room.width
  const path = eight(W / 2, loopAt, loop.A, loop.B)
  return (
    <div className="home-wall" aria-hidden="true">
      {shown && <img className="home-picture" src={shown} alt="" draggable={false} style={as ? { filter: `brightness(${as.dim.toFixed(3)})${as.soft > 0.0002 ? ` blur(${(as.soft * room.height).toFixed(1)}px)` : ''}` } : undefined} />}
      {shown && <div className="home-shade" />}
      {name && (
      <svg className="home-film" width={W} height={room.height} style={{ '--film': `${loop.W}px` } as React.CSSProperties}>
        {/* Clear film: its two edges with their holes, and the lines between its frames; faint behind the name. */}
        <defs>
          <radialGradient id="home-film-behind" gradientUnits="userSpaceOnUse" cx={W / 2} cy={middle} r={set.width / 2 + loop.W} gradientTransform={`translate(0 ${middle * 0.5}) scale(1 0.5)`}>
            <stop offset="0.7" stopColor="var(--home-film-faint)" />
            <stop offset="1" stopColor="var(--home-over)" />
          </radialGradient>
          <mask id="home-film-cut" maskUnits="userSpaceOnUse" x="0" y="0" width={W} height={room.height}>
            <path className="edge" d={path} />
            <path className="inner" d={path} />
            <path className="holes" d={path} />
            <path className="lines" d={path} />
          </mask>
          <mask id="home-film-fade" maskUnits="userSpaceOnUse" x="0" y="0" width={W} height={room.height}>
            <rect width={W} height={room.height} fill={first ? 'var(--home-over)' : 'url(#home-film-behind)'} />
          </mask>
        </defs>
        <g mask="url(#home-film-fade)">
          <rect className="body" width={W} height={room.height} mask="url(#home-film-cut)" />
        </g>
      </svg>
      )}
      {name &&
        set.lines.map((l, i) =>
          block ? (
            <svg key={i} className="home-name" data-name={l.text} viewBox={`0 0 ${l.width / l.size} 1`} style={{ fontSize: l.size, width: l.width, height: l.size, top: middle - l.y, left: W / 2 }}>
              <path d={wordPath(l.text).d} />
            </svg>
          ) : (
            <span key={i} className="home-name" data-name={l.text} style={{ fontFamily: font, fontSize: l.size, top: middle - l.y, left: W / 2 }}>
              {l.text}
            </span>
          ),
        )}
    </div>
  )
}

/** An 8 lying on its side. */
function eight(x: number, y: number, a: number, b: number): string {
  const n = 160
  return Array.from({ length: n }, (_, i) => {
    const t = (i / n) * Math.PI * 2
    return `${i ? 'L' : 'M'}${(x + a * Math.sin(t)).toFixed(1)} ${(y - b * Math.sin(2 * t)).toFixed(1)}`
  }).join('') + 'Z'
}
