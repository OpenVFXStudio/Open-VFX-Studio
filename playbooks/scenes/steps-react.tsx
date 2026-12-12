// ovs-example: {"title": "Steps with transitions (React)", "about": "Three full-frame cards played back to back with Series, each sliding into the next (transition), its colour easing with interpolateColors.", "durationSec": 4.5, "props": {"steps": ["Import", "Edit", "Export"]}}
import { Series, interpolate, interpolateColors, transition, useFrame, useScene, Easing } from '@ovs/scene'

export const meta = { transparent: false }

const COLORS = ['#3a0ca3', '#4361ee', '#4cc9f0', '#3a0ca3']

function Card({ index, text, next }: { index: number; text: string; next?: string }) {
  const frame = useFrame()
  const { fps } = useScene()
  const length = Math.round(fps * 1.5)
  // The last card stays; the others slide into the next one in their last half second.
  const t = next === undefined ? 0 : Easing.inOutCubic(interpolate(frame, [length - fps * 0.5, length], [0, 1]))
  const s = transition('slide', t)
  const bg = interpolateColors(frame, [0, length], [COLORS[index]!, COLORS[index + 1]!])
  const card = { position: 'absolute' as const, inset: 0, display: 'flex', alignItems: 'center', justifyContent: 'center', fontFamily: '"Segoe UI", Arial, sans-serif', fontSize: 170, fontWeight: 800, color: 'white' }
  return (
    <>
      <div style={{ ...card, background: bg, ...s.out }}>{`${index + 1}. ${text}`}</div>
      {t > 0 && <div style={{ ...card, background: COLORS[index + 1], ...s.in }}>{`${index + 2}. ${next}`}</div>}
    </>
  )
}

export default function Steps({ steps = ['Import', 'Edit', 'Export'] }: { steps?: string[] }) {
  const { fps } = useScene()
  return (
    <Series>
      {steps.map((s, i) => (
        <Series.Sequence key={i} durationInFrames={Math.round(fps * 1.5)}>
          <Card index={i % 3} text={s} next={steps[i + 1]} />
        </Series.Sequence>
      ))}
    </Series>
  )
}
