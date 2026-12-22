<!-- ovs-guide: {"title":"React scenes","about":"Writing a scene as a React component (.tsx/.jsx): useFrame, Sequence, Series, Loop, npm packages with install_scene_package, the title-card example."} -->
# React scenes

For component-shaped work (data-driven layouts, many props, reusable parts), write a React scene: default-export a
component (its props come from `add_scene(props)`; optional `export const meta = { transparent?: boolean }`). Every
frame is a pure function of `useFrame()`: no CSS animations, timers or `requestAnimationFrame` here. Import from
`@ovs/scene`, `react`, three, d3, lottie-web, animejs and motion (no install needed), files in the project, and npm packages installed in the project:
`install_scene_package(name, version?)` installs one after the user says yes in OVS (tell them what and why); they see the exact
version, who published it and how many packages come along. OVS's five need no install. An import that is not installed fails with a message naming it.

`@ovs/scene` for React: `useFrame()` (frame within the nearest `<Sequence>`), `useScene()` (`{fps, width, height,
durationInFrames, props}`), `<Sequence from durationInFrames?>`, `<Series>` with `<Series.Sequence durationInFrames>`
(back to back), `<Loop durationInFrames times?>`, `Img` (an `<img>` the frame waits for), `asset(path)`,
`useHold(label)`, and the kit.

<!-- example:title-card.tsx -->
```tsx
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
        fontFamily: 'Arial, Helvetica, sans-serif',
        fontWeight: 800,
        fontSize: 120,
        color: 'white',
        textShadow: '0 4px 24px rgba(0,0,0,0.6)',
        opacity,
        transform: `translateY(${(1 - pop) * 80}px) scale(${0.8 + 0.2 * pop})`,
      }}
    >
      {text}
    </div>
  )
}

function Subtitle({ text }: { text: string }) {
  const frame = useFrame()
  const x = interpolate(frame, [0, 20], [-60, 0], { easing: Easing.outBack })
  const opacity = interpolate(frame, [0, 20], [0, 1])
  return <div style={{ fontFamily: 'Arial, sans-serif', fontSize: 44, color: '#ffd24a', opacity, transform: `translateX(${x}px)` }}>{text}</div>
}

export default function TitleCard({ title = 'Open VFX Studio', subtitle = 'Edited by an agent' }: { title?: string; subtitle?: string }) {
  const { width, height } = useScene()
  return (
    <div style={{ position: 'absolute', left: 0, top: 0, width, height, display: 'flex', flexDirection: 'column', alignItems: 'center', justifyContent: 'center', gap: 24 }}>
      <Title text={title} />
      <Sequence from={12}>
        <Subtitle text={subtitle} />
      </Sequence>
    </div>
  )
}
```
