// "One colour only" as SVG filters: what an adjustment clip's backdrop can draw. How near a pixel is to the picked colour
// is the length of three sums over the logarithms of its levels (@ovs/project pick.ts), and filters have those: a curve, a
// matrix, squares, one sum and a curve again, which end in the alpha the changed picture is laid over the plain one with.
// The render and a clip's own grade read the same distance from a table; crates/ovs-render/tests/adjust_parity.rs says
// how near this comes.
import { pickAxes, pickLevel, pickScale, type PickValues } from '@ovs/project/pick'

type Primitive = { tag: string; at: Record<string, string>; inside?: Primitive[] }
const num = (n: number): string => String(Math.round(n * 1e6) / 1e6)
const LEVELS = Array.from({ length: 256 }, (_, i) => i / 255)

/** `changed` where the picture is near the picked colour, the picture itself elsewhere; the result is called `result`. */
export function pickedOnly(p: PickValues, changed: string, result = 'picked'): Primitive[] {
  const { rows, at } = pickAxes(p.color)
  // The sums are drawn as large as 8 bits allow: from here on nothing is picked.
  const reach = Math.min(1, Math.max(p.range + p.edge, 1 / 255))
  const curve = (of: (c: number) => number, from: string, to: string): Primitive => ({
    tag: 'feComponentTransfer',
    at: { in: from, result: to },
    inside: ['feFuncR', 'feFuncG', 'feFuncB'].map((tag) => ({ tag, at: { type: 'table', tableValues: LEVELS.map((c) => num(of(c))).join(' ') } })),
  })
  const sums = rows.map((r, i) => `${r.map((w) => num((w * 0.5) / reach)).join(' ')} 0 ${num(0.5 - (at[i]! * 0.5) / reach)}`).join(' ')
  // The alpha is 1 - (distance / reach)², so its curve takes the root again; at 0 lies all that is further, too.
  const share = LEVELS.map((q) => num(pickLevel((q === 0 ? 1 : reach * Math.sqrt(1 - q)) * 255, p) / 255)).join(' ')
  return [
    curve(pickScale, 'SourceGraphic', `${result}-1`),
    { tag: 'feColorMatrix', at: { in: `${result}-1`, type: 'matrix', values: `${sums} 0 0 0 1 0`, result: `${result}-2` } },
    curve((c) => (2 * c - 1) ** 2, `${result}-2`, `${result}-3`),
    { tag: 'feColorMatrix', at: { in: `${result}-3`, type: 'matrix', values: '0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 -1 -1 -1 0 1', result: `${result}-4` } },
    { tag: 'feComponentTransfer', at: { in: `${result}-4`, result: `${result}-5` }, inside: [{ tag: 'feFuncA', at: { type: 'table', tableValues: share } }] },
    { tag: 'feComposite', at: { in: changed, in2: `${result}-5`, operator: 'in', result: `${result}-6` } },
    { tag: 'feComposite', at: { in: `${result}-6`, in2: 'SourceGraphic', operator: 'over', result } },
  ]
}
