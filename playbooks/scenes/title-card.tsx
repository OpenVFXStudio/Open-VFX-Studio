// ovs-example: {"title": "Title card (React)", "about": "The same kind of title as title-card.html, as a React scene: each frame is a function of useFrame(), with spring, interpolate and Sequence from @ovs/scene.", "durationSec": 3, "props": {"title": "Launch day", "subtitle": "Made with Open VFX Studio"}}
import { Sequence, interpolate, spring, useFrame, useScene, Easing } from '@ovs/scene'

export const meta = { transparent: true }

function Title({ text }: { text: string }) {
  const frame = useFrame()
  const { fps } = useScene()
  const pop = spring({ frame, fps, stiffness: 120, damping: 12 })
  const opacity = interpolate(frame, [0, 10], [0, 1])
  return (
    <div
      style={{
        fontFamily: '"Segoe UI", Arial, sans-serif',
        fontWeight: 800,
        fontSize: 150,
        color: 'white',
        textShadow: '0 6px 30px rgba(0,0,0,0.55)',
        opacity,
        transform: `translateY(${(1 - pop) * 90}px) scale(${0.85 + 0.15 * pop})`,
      }}
    >
      {text}
    </div>
  )
}

function Subtitle({ text }: { text: string }) {
  const frame = useFrame()
  const x = interpolate(frame, [0, 18], [-80, 0], { easing: Easing.outCubic })
  const opacity = interpolate(frame, [0, 18], [0, 1])
  return <div style={{ fontFamily: '"Segoe UI", Arial, sans-serif', fontSize: 54, color: '#ffd24a', opacity, transform: `translateX(${x}px)` }}>{text}</div>
}

export default function TitleCard({ title = 'Launch day', subtitle = 'Made with Open VFX Studio' }: { title?: string; subtitle?: string }) {
  const { width, height } = useScene()
  return (
    <div style={{ position: 'absolute', left: 0, top: 0, width, height, display: 'flex', flexDirection: 'column', alignItems: 'center', justifyContent: 'center', gap: 28 }}>
      <Title text={title} />
      <Sequence from={14}>
        <Subtitle text={subtitle} />
      </Sequence>
    </div>
  )
}
