// Transitions between two layers: the styles for the outgoing and the incoming layer at progress 0..1.
export type TransitionKind = 'fade' | 'slide' | 'wipe' | 'zoom' | 'clockWipe' | 'blur'
export type Direction = 'left' | 'right' | 'up' | 'down'
export type Style = Record<string, string | number>

const r = (v: number) => Math.round(v * 1e4) / 1e4

export function transition(
  kind: TransitionKind,
  progress: number,
  opts: { direction?: Direction } = {},
): { out: Style; in: Style } {
  const p = Math.min(1, Math.max(0, progress))
  const dir = opts.direction ?? 'left'
  switch (kind) {
    case 'fade':
      return { out: { opacity: r(1 - p) }, in: { opacity: r(p) } }
    case 'slide': {
      const axis = dir === 'left' || dir === 'right' ? 'X' : 'Y'
      const sign = dir === 'left' || dir === 'up' ? -1 : 1
      return {
        out: { transform: `translate${axis}(${r(sign * p * 100)}%)` },
        in: { transform: `translate${axis}(${r(-sign * (1 - p) * 100)}%)` },
      }
    }
    case 'wipe': {
      const x = `${r((1 - p) * 100)}%`
      const inset = { left: `0 0 0 ${x}`, right: `0 ${x} 0 0`, up: `${x} 0 0 0`, down: `0 0 ${x} 0` }[dir]
      return { out: {}, in: { clipPath: `inset(${inset})` } }
    }
    case 'zoom':
      return {
        out: { transform: `scale(${r(1 + 0.2 * p)})`, opacity: r(1 - p) },
        in: { transform: `scale(${r(0.8 + 0.2 * p)})`, opacity: r(p) },
      }
    case 'clockWipe': {
      const deg = r(p * 360)
      const mask = `conic-gradient(#000 ${deg}deg, transparent ${deg}deg)`
      return { out: {}, in: { maskImage: mask, WebkitMaskImage: mask } }
    }
    case 'blur':
      return {
        out: { filter: `blur(${r(20 * p)}px)`, opacity: r(1 - p) },
        in: { filter: `blur(${r(20 * (1 - p))}px)`, opacity: r(p) },
      }
    default:
      throw new Error(`transition: unknown kind "${String(kind)}" (fade, slide, wipe, zoom, clockWipe, blur)`)
  }
}
