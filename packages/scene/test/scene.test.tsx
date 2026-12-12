import { describe, it, expect, afterEach } from 'vitest'
import { render, cleanup } from '@testing-library/react'
import {
  interpolate, Easing, spring, Sequence, SceneProvider, useFrame, useHold, mountScene, asset,
} from '../src/index'

afterEach(cleanup)

describe('interpolate', () => {
  it('maps linearly, clamps by default, extrapolates when unclamped', () => {
    expect(interpolate(15, [0, 30], [0, 100])).toBe(50)
    expect(interpolate(120, [0, 30], [0, 100])).toBe(100)
    expect(interpolate(120, [0, 30], [0, 100], { clamp: false })).toBe(400)
  })
  it('supports multi-segment ranges and easing', () => {
    expect(interpolate(15, [0, 10, 20], [0, 1, 0])).toBe(0.5)
    expect(interpolate(0.5, [0, 1], [0, 1], { easing: Easing.inOutCubic })).toBeCloseTo(0.5)
    expect(Easing.outBack(1)).toBeCloseTo(1)
  })
})

describe('spring', () => {
  it('starts at 0 and settles at 1', () => {
    expect(spring({ frame: 0, fps: 30 })).toBe(0)
    expect(Math.abs(spring({ frame: 60, fps: 30 }) - 1)).toBeLessThan(0.01)
  })
})

const config = { fps: 30, width: 100, height: 100, durationInFrames: 100, props: {} }
function Probe() {
  return <span data-testid="p">{useFrame()}</span>
}

describe('Sequence', () => {
  it('offsets the frame and hides children outside its range', () => {
    const a = render(<SceneProvider config={config} frame={25}><Sequence from={10}><Probe /></Sequence></SceneProvider>)
    expect(a.getByTestId('p').textContent).toBe('15')
    a.unmount()
    const b = render(<SceneProvider config={config} frame={5}><Sequence from={10}><Probe /></Sequence></SceneProvider>)
    expect(b.queryByTestId('p')).toBeNull()
  })
  it('hides children after durationInFrames', () => {
    const r = render(<SceneProvider config={config} frame={20}><Sequence from={10} durationInFrames={10}><Probe /></Sequence></SceneProvider>)
    expect(r.queryByTestId('p')).toBeNull()
  })
})

describe('mountScene', () => {
  it('seek renders the requested frame', async () => {
    ;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = false
    function Scene() { return <div id="out">{useFrame()}</div> }
    mountScene(Scene, {}, config)
    const ovs = (window as any).__ovs
    await ovs.ready
    expect(ovs.durationInFrames).toBe(100)
    await ovs.seek(12)
    expect(document.getElementById('out')!.textContent).toBe('12')
  })

  it('seek waits for holds', async () => {
    ;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = false
    function Held() {
      const release = useHold('test')
      setTimeout(release, 50)
      return <div id="held" />
    }
    function Scene() { return useFrame() === 3 ? <Held /> : <div /> }
    mountScene(Scene, {}, config)
    const ovs = (window as any).__ovs
    await ovs.ready
    const t0 = performance.now()
    await ovs.seek(3)
    expect(performance.now() - t0).toBeGreaterThanOrEqual(48)
    expect(document.getElementById('held')).not.toBeNull()
  })

  it('setProps rerenders with new props', async () => {
    ;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = false
    function Scene(p: { label?: string }) { return <div id="lbl">{p.label}</div> }
    mountScene(Scene, {}, { ...config, props: { label: 'a' } })
    const ovs = (window as any).__ovs
    await ovs.ready
    await ovs.setProps({ label: 'b' })
    expect(document.getElementById('lbl')!.textContent).toBe('b')
  })

  it('times out on a never-released hold, then recovers once released', async () => {
    ;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = false
    let release: () => void = () => {}
    function Stuck() { release = useHold('stuck-thing'); return <div /> }
    function Scene() { return useFrame() === 1 ? <Stuck /> : <div id="ok">{useFrame()}</div> }
    mountScene(Scene, {}, { ...config, holdTimeoutMs: 100 })
    const ovs = (window as any).__ovs
    await ovs.ready
    await expect(ovs.seek(1)).rejects.toThrow(/stuck-thing/)
    release()
    await ovs.seek(2)
    expect(document.getElementById('ok')!.textContent).toBe('2')
  })

  it('a second mountScene replaces the first cleanly', async () => {
    ;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = false
    mountScene(() => <div id="a">A</div>, {}, config)
    await (window as any).__ovs.ready
    mountScene(() => <div id="b">B</div>, {}, config)
    await (window as any).__ovs.ready
    expect(document.getElementById('a')).toBeNull()
    expect(document.getElementById('b')).not.toBeNull()
  })
})

describe('asset', () => {
  it('passes absolute URLs through and encodes relative paths', () => {
    expect(asset('https://x.test/a b.png')).toBe('https://x.test/a b.png')
    expect(asset('data:image/png;base64,AAA')).toBe('data:image/png;base64,AAA')
    expect(asset('img/한 글.png')).toBe('/assets/img/' + encodeURIComponent('한 글.png'))
  })

  it('appends __OVS_ASSET_QUERY__ (media token, R26) to relative paths only', () => {
    const g = globalThis as { __OVS_ASSET_QUERY__?: string; __OVS_ASSET_BASE__?: string }
    g.__OVS_ASSET_BASE__ = 'http://127.0.0.1:1/media/'
    g.__OVS_ASSET_QUERY__ = '?mt=abc'
    try {
      expect(asset('img/a b.png')).toBe('http://127.0.0.1:1/media/img/a%20b.png?mt=abc')
      expect(asset('https://x.test/a.png')).toBe('https://x.test/a.png')
      expect(asset('data:image/png;base64,AAA')).toBe('data:image/png;base64,AAA')
    } finally {
      delete g.__OVS_ASSET_QUERY__
      delete g.__OVS_ASSET_BASE__
    }
  })
})
