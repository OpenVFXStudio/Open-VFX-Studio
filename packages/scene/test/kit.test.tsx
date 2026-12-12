// The animation kit (spec: 2026-12-08-motion-graphics-2-design.md, goal 3): every helper is a pure function of time.
import { describe, it, expect, afterEach } from 'vitest'
import { render, cleanup } from '@testing-library/react'
import {
  Easing, cubicBezier, steps, interpolateColors, noise, noise2, wiggle,
  Series, Loop, seriesAt, loopFrame, stagger, staggerProgress, SceneProvider, useFrame,
  typeOn, splitWords, splitLetters, countUp, transition, drawOn, morph, circleReveal, safeArea, fitText,
} from '../src/index'

afterEach(cleanup)

describe('easing', () => {
  const names = ['Sine', 'Quad', 'Cubic', 'Quart', 'Quint', 'Expo', 'Circ', 'Back', 'Elastic', 'Bounce'] as const
  it('every curve starts at 0 and ends at 1', () => {
    for (const n of names) {
      for (const kind of ['in', 'out', 'inOut'] as const) {
        const f = (Easing as Record<string, (t: number) => number>)[`${kind}${n}`]!
        expect(f, `${kind}${n}`).toBeTypeOf('function')
        expect(f(0), `${kind}${n}(0)`).toBeCloseTo(0, 6)
        expect(f(1), `${kind}${n}(1)`).toBeCloseTo(1, 6)
      }
    }
    expect(Easing.linear(0.3)).toBe(0.3)
  })
  it('known midpoints', () => {
    expect(Easing.inQuad(0.5)).toBeCloseTo(0.25)
    expect(Easing.outQuad(0.5)).toBeCloseTo(0.75)
    expect(Easing.inOutQuad(0.5)).toBeCloseTo(0.5)
    expect(Easing.inCubic(0.5)).toBeCloseTo(0.125)
    expect(Easing.inSine(0.5)).toBeCloseTo(1 - Math.cos(Math.PI / 4))
    expect(Easing.outBounce(0.5)).toBeCloseTo(0.765625)
    expect(Easing.inOutCubic(0.5)).toBeCloseTo(0.5)
    expect(Easing.outBack(0.5)).toBeGreaterThan(1 - 0.125) // overshoots ahead of cubic
  })
  it('cubicBezier matches CSS curves', () => {
    expect(cubicBezier(0, 0, 1, 1)(0.3)).toBeCloseTo(0.3, 4)
    expect(cubicBezier(0.42, 0, 0.58, 1)(0.5)).toBeCloseTo(0.5, 4)
    expect(cubicBezier(0.25, 0.1, 0.25, 1)(0.5)).toBeCloseTo(0.8024, 3) // CSS "ease"
    expect(cubicBezier(0.25, 0.1, 0.25, 1)(0)).toBe(0)
    expect(cubicBezier(0.25, 0.1, 0.25, 1)(1)).toBe(1)
  })
  it('steps jumps like CSS steps()', () => {
    expect(steps(4)(0.3)).toBe(0.25)
    expect(steps(4, 'start')(0.3)).toBe(0.5)
    expect(steps(4)(1)).toBe(1)
    // jump-start: the first jump is at the start, like CSS
    expect(steps(4, 'start')(0)).toBe(0.25)
    expect(steps(4, 'start')(-0.1)).toBe(0)
    expect(steps(4)(0)).toBe(0)
  })
})

describe('interpolateColors', () => {
  it('blends hex, rgb and hsl and writes rgba()', () => {
    expect(interpolateColors(5, [0, 10], ['#000000', '#ffffff'])).toBe('rgba(128, 128, 128, 1)')
    expect(interpolateColors(0, [0, 10], ['hsl(120, 100%, 50%)', '#fff'])).toBe('rgba(0, 255, 0, 1)')
    expect(interpolateColors(10, [0, 10], ['#f00', 'rgba(0, 0, 255, 0.5)'])).toBe('rgba(0, 0, 255, 0.5)')
    expect(interpolateColors(15, [0, 10, 20], ['#000', '#fff', '#000'])).toBe('rgba(128, 128, 128, 1)')
  })
  it('clamps outside the range and names a colour it cannot read', () => {
    expect(interpolateColors(-5, [0, 10], ['#f00', '#00f'])).toBe('rgba(255, 0, 0, 1)')
    expect(() => interpolateColors(1, [0, 10], ['tomato-ish', '#000'])).toThrow(/tomato-ish/)
  })
})

describe('noise and wiggle', () => {
  it('is deterministic, seeded, smooth and within [-1, 1]', () => {
    expect(noise(7, 3.3)).toBe(noise(7, 3.3))
    expect(noise('a', 3.3)).not.toBe(noise('b', 3.3))
    let lo = 0, hi = 0
    for (let i = 0; i < 2000; i++) {
      const v = noise(1, i * 0.037)
      lo = Math.min(lo, v)
      hi = Math.max(hi, v)
      expect(Math.abs(noise(1, i * 0.037) - noise(1, i * 0.037 + 0.001))).toBeLessThan(0.01)
    }
    expect(lo).toBeGreaterThanOrEqual(-1)
    expect(hi).toBeLessThanOrEqual(1)
    expect(hi - lo).toBeGreaterThan(0.5) // it actually moves
    expect(noise2(3, 1.5, 2.5)).toBe(noise2(3, 1.5, 2.5))
    expect(Math.abs(noise2(3, 1.5, 2.5))).toBeLessThanOrEqual(1)
  })
  it('wiggle shakes within its amplitude, the same every time', () => {
    const a = wiggle(42, { fps: 30, freq: 3, amp: 12, rotate: 2, seed: 'cam' })
    expect(a).toEqual(wiggle(42, { fps: 30, freq: 3, amp: 12, rotate: 2, seed: 'cam' }))
    expect(Math.abs(a.x)).toBeLessThanOrEqual(12)
    expect(Math.abs(a.y)).toBeLessThanOrEqual(12)
    expect(Math.abs(a.rotate)).toBeLessThanOrEqual(2)
    expect(a.x).not.toBe(a.y)
  })
})

describe('sequencing', () => {
  it('seriesAt and loopFrame', () => {
    expect(seriesAt([10, 20, 5], 0)).toEqual({ index: 0, frame: 0 })
    expect(seriesAt([10, 20, 5], 15)).toEqual({ index: 1, frame: 5 })
    expect(seriesAt([10, 20, 5], 34)).toEqual({ index: 2, frame: 4 })
    expect(seriesAt([10, 20, 5], 35)).toBeNull()
    expect(loopFrame(25, 10)).toBe(5)
    expect(loopFrame(25, 10, 2)).toBeNull()
    // a loop of no frames plays nothing (never NaN)
    expect(loopFrame(5, 0)).toBeNull()
  })
  it('stagger and staggerProgress', () => {
    expect(stagger(3, 4)).toBe(12)
    expect(stagger(3, 4, 10)).toBe(22)
    expect(staggerProgress(10, 2, { each: 5, duration: 10 })).toBe(0) // starts at frame 10
    expect(staggerProgress(15, 2, { each: 5, duration: 10 })).toBe(0.5)
    expect(staggerProgress(99, 2, { each: 5, duration: 10 })).toBe(1)
  })
  const config = { fps: 30, width: 100, height: 100, durationInFrames: 100, props: {} }
  const Probe = ({ id }: { id: string }) => <span data-testid={id}>{useFrame()}</span>
  it('Series plays children back to back', () => {
    const at = (frame: number) => render(
      <SceneProvider config={config} frame={frame}>
        <Series>
          <Series.Sequence durationInFrames={10}><Probe id="a" /></Series.Sequence>
          <Series.Sequence durationInFrames={20}><Probe id="b" /></Series.Sequence>
        </Series>
      </SceneProvider>,
    )
    const r = at(14)
    expect(r.queryByTestId('a')).toBeNull()
    expect(r.getByTestId('b').textContent).toBe('4')
    r.unmount()
    expect(at(3).getByTestId('a').textContent).toBe('3')
  })
  it('Loop repeats its window', () => {
    const r = render(<SceneProvider config={config} frame={23}><Loop durationInFrames={10}><Probe id="l" /></Loop></SceneProvider>)
    expect(r.getByTestId('l').textContent).toBe('3')
  })
})

describe('text', () => {
  it('typeOn, splitting and counters', () => {
    expect(typeOn('Hello', 0)).toBe('')
    expect(typeOn('Hello', 0.5)).toBe('He')
    expect(typeOn('Hello', 1)).toBe('Hello')
    expect(typeOn('안녕하세요', 0.4)).toBe('안녕')
    expect(splitWords('Hello  big world')).toEqual(['Hello', 'big', 'world'])
    expect(splitLetters('Hi 😀')).toEqual(['H', 'i', ' ', '😀'])
    expect(countUp(0, 1000, 0.5)).toBe('500')
    expect(countUp(0, 10, 0.25, { decimals: 1 })).toBe('2.5')
    expect(countUp(0, 12345, 1, { separator: ',' })).toBe('12,345')
  })
})

describe('transitions', () => {
  it('fade', () => {
    expect(transition('fade', 0.25)).toEqual({ out: { opacity: 0.75 }, in: { opacity: 0.25 } })
  })
  it('slide, both ways', () => {
    expect(transition('slide', 0.5)).toEqual({ out: { transform: 'translateX(-50%)' }, in: { transform: 'translateX(50%)' } })
    expect(transition('slide', 0.5, { direction: 'down' })).toEqual({ out: { transform: 'translateY(50%)' }, in: { transform: 'translateY(-50%)' } })
  })
  it('wipe, zoom, clock wipe and blur at 0, 0.5 and 1', () => {
    expect(transition('wipe', 0.5).in).toEqual({ clipPath: 'inset(0 0 0 50%)' })
    expect(transition('wipe', 1).in).toEqual({ clipPath: 'inset(0 0 0 0%)' })
    expect(transition('zoom', 0.5)).toEqual({ out: { transform: 'scale(1.1)', opacity: 0.5 }, in: { transform: 'scale(0.9)', opacity: 0.5 } })
    expect(transition('clockWipe', 0.5).in).toEqual({
      maskImage: 'conic-gradient(#000 180deg, transparent 180deg)',
      WebkitMaskImage: 'conic-gradient(#000 180deg, transparent 180deg)',
    })
    expect(transition('blur', 0)).toEqual({ out: { filter: 'blur(0px)', opacity: 1 }, in: { filter: 'blur(20px)', opacity: 0 } })
    expect(() => transition('spin' as never, 0.5)).toThrow(/spin/)
  })
})

describe('paths and masks', () => {
  it('drawOn', () => {
    expect(drawOn(200, 0.25)).toEqual({ strokeDasharray: '200', strokeDashoffset: 150 })
  })
  it('morph between paths with the same commands', () => {
    expect(morph('M0 0 L10 10', 'M10 0 L20 20', 0.5)).toBe('M5 0 L15 15')
    expect(morph('M0,0 C 1 2 3 4 5 6Z', 'M2,2 C 3 4 5 6 7 8 Z', 1)).toBe('M2 2 C3 4 5 6 7 8 Z')
    expect(() => morph('M0 0 L1 1', 'M0 0 C1 1 2 2 3 3', 0.5)).toThrow(/M L.*M C/)
    // an arc's two flags stay 0 or 1: they switch at the middle, the rest moves
    expect(morph('M0 0 A10 10 0 0 1 20 0', 'M0 0 A20 20 90 1 0 40 0', 0.25)).toBe('M0 0 A12.5 12.5 22.5 0 1 25 0')
    expect(morph('M0 0 A10 10 0 0 1 20 0', 'M0 0 A20 20 90 1 0 40 0', 0.75)).toBe('M0 0 A17.5 17.5 67.5 1 0 35 0')
  })
  it('circleReveal', () => {
    expect(circleReveal(0.5)).toEqual({ clipPath: 'circle(71% at 50% 50%)' })
    expect(circleReveal(1, { x: '0%', y: '100%' })).toEqual({ clipPath: 'circle(142% at 0% 100%)' })
  })
})

describe('layout', () => {
  it('safe areas', () => {
    expect(safeArea(1920, 1080, 'title')).toEqual({ x: 96, y: 54, width: 1728, height: 972 })
    const a = safeArea(1920, 1080, 'action')
    expect(a.x).toBeCloseTo(67.2)
    expect(a.width).toBeCloseTo(1785.6)
  })
  it('fitText picks the largest size that fits', () => {
    const measure = (text: string, font: string) => text.length * parseFloat(font.match(/(\d+(\.\d+)?)px/)![1]!) * 0.5
    expect(fitText('abcd', { width: 200 }, { family: 'Inter', maxSize: 500 }, measure)).toBe(100)
    expect(fitText('abcd', { width: 200, height: 60 }, { family: 'Inter', lineHeight: 1.2 }, measure)).toBe(50)
    expect(fitText('abcd', { width: 2 }, { family: 'Inter', minSize: 8 }, measure)).toBe(8)
  })
})
