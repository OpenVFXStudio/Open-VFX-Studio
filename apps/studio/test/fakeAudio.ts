/** A stand-in for the Web Audio API: the graph the preview builds, and what it does to a sound (`through`). */
export class Param {
  value: number
  constructor(v: number) {
    this.value = v
  }
  setTargetAtTime(v: number) {
    this.value = v
  }
  setValueAtTime(v: number) {
    this.value = v
  }
  cancelScheduledValues() {}
}
type Link = { to: Node; output: number; input: number }
export class Node {
  links: Link[] = []
  channelCount = 2
  channelCountMode = 'max'
  channelInterpretation = 'speakers'
  constructor(
    readonly kind: string,
    readonly ctx: FakeContext,
  ) {}
  connect(to: Node, output = 0, input = 0) {
    this.links.push({ to, output, input })
    return to
  }
  disconnect(to?: Node) {
    this.links = to ? this.links.filter((l) => l.to !== to) : []
  }
}
export class Gain extends Node {
  gain = new Param(1)
}
export class Analyser extends Node {
  fftSize = 2048
  peak = 0
  getFloatTimeDomainData(out: Float32Array) {
    out.fill(0)
    out[0] = -this.peak
  }
}
export class FakeContext {
  static made: FakeContext[] = []
  static refuse = false
  state: 'suspended' | 'running' = 'suspended'
  currentTime = 0
  destination = new Node('speakers', this)
  sources: { el: HTMLMediaElement; node: Node }[] = []
  analysers: Analyser[] = []
  resumed = 0
  suspended = 0
  constructor() {
    if (FakeContext.refuse) throw new Error('no audio device')
    FakeContext.made.push(this)
  }
  createMediaElementSource(el: HTMLMediaElement) {
    const node = new Node('source', this)
    this.sources.push({ el, node })
    return node
  }
  createGain() {
    return new Gain('gain', this)
  }
  createChannelSplitter() {
    return new Node('splitter', this)
  }
  createChannelMerger() {
    return new Node('merger', this)
  }
  createAnalyser() {
    const a = new Analyser('analyser', this)
    this.analysers.push(a)
    return a
  }
  /** As in the browser, the state does not say so at once. */
  suspend() {
    this.suspended++
    return Promise.resolve()
  }
  resume() {
    this.resumed++
    this.state = 'running'
    return Promise.resolve()
  }

  /** What `el` reaches the speakers as: each side's share of the left and the right it plays, `[ll, lr, rl, rr]`. */
  through(el: HTMLMediaElement): [number, number, number, number] {
    const src = this.sources.find((s) => s.el === el)
    if (!src) return [0, 0, 0, 0]
    const out: [number, number, number, number] = [0, 0, 0, 0]
    // `sides`: how much of [left, right] the signal's two channels hold; after a splitter, one of them.
    const walk = (n: Node, sides: number[][]) => {
      let now = sides
      if (n instanceof Gain) now = now.map((s) => s.map((v) => v * n.gain.value))
      if (n === this.destination) {
        out[0] += now[0]![0]!
        out[1] += now[0]![1]!
        out[2] += now[1]![0]!
        out[3] += now[1]![1]!
        return
      }
      for (const l of n.links) {
        const none = [0, 0]
        const next = n.kind === 'splitter' ? [now[l.output]!, none] : now
        walk(l.to, l.to.kind === 'merger' ? (l.input === 0 ? [next[0]!, none] : [none, next[0]!]) : next)
      }
    }
    walk(src.node, [
      [1, 0],
      [0, 1],
    ])
    return out
  }
}
