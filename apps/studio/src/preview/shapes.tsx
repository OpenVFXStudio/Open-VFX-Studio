// A layer's drawn masks in the preview: an SVG mask on the layer's box, white where the picture is kept. The render
// draws the same shapes itself (ovs-render compose/shapes.rs); crates/ovs-render/tests/shapes_parity.rs puts this very
// markup in a browser and compares the two.
import { useId, type CSSProperties, type ReactNode } from 'react'
import type { ShapeAt } from '@ovs/project/values'
import { useCut } from '../cut/state'
import type { Picture, PlayerLayer } from './player'

const num = (n: number): string => String(Math.round(n * 1e4) / 1e4)

/** A pen shape's outline as SVG path data, its box's middle at 0,0. */
export function penPath(points: NonNullable<ShapeAt['points']>, w: number, h: number): string {
  const at = (x: number, y: number) => `${num(x * w)} ${num(y * h)}`
  return (
    points
      .map((p, i) => {
        const q = points[(i + 1) % points.length]!
        const start = i === 0 ? `M${at(p.x, p.y)}` : ''
        if (!p.out && !q.in) return `${start}L${at(q.x, q.y)}`
        return `${start}C${at(p.x + (p.out?.x ?? 0), p.y + (p.out?.y ?? 0))} ${at(q.x + (q.in?.x ?? 0), q.y + (q.in?.y ?? 0))} ${at(q.x, q.y)}`
      })
      .join('') + 'Z'
  )
}

/** The mask of `shapes` on a picture `w`×`h` project pixels large, as SVG markup: `<mask id>` with what it needs. */
export function maskMarkup(id: string, shapes: readonly ShapeAt[], w: number, h: number): string {
  const one = (s: ShapeAt, i: number): string => {
    const fill = s.invert ? '#000' : '#fff'
    const soft = s.feather > 0 ? ` filter="url(#${id}-${i})"` : ''
    const shape =
      s.kind === 'pen'
        ? `<path d="${penPath(s.points ?? [], s.w, s.h)}"/>`
        : s.kind === 'ellipse'
          ? `<ellipse rx="${num(s.w / 2)}" ry="${num(s.h / 2)}"/>`
          : `<rect x="${num(-s.w / 2)}" y="${num(-s.h / 2)}" width="${num(s.w)}" height="${num(s.h)}"/>`
    // The blur goes on a group around the turned shape: over what the picture shows and what it reaches from outside.
    const pad = 2 * s.feather + 2
    const blur = soft
      ? `<filter id="${id}-${i}" filterUnits="userSpaceOnUse" x="${num(-w / 2 - pad)}" y="${num(-h / 2 - pad)}" width="${num(w + 2 * pad)}" height="${num(h + 2 * pad)}" color-interpolation-filters="sRGB"><feGaussianBlur stdDeviation="${num(s.feather / 2)}"/></filter>`
      : ''
    return `${blur}<g fill="${fill}"${soft}><g transform="translate(${num(s.x)} ${num(s.y)}) rotate(${num(s.rotation)})">${shape}</g></g>`
  }
  const kept = shapes.filter((s) => !s.invert)
  const holes = shapes.filter((s) => s.invert)
  // No shape that keeps: all of the picture is kept, less the holes.
  const base = kept.length === 0 ? `<rect x="${num(-w / 2)}" y="${num(-h / 2)}" width="${num(w)}" height="${num(h)}" fill="#fff"/>` : ''
  return `<mask id="${id}" x="0" y="0" width="1" height="1" maskContentUnits="objectBoundingBox" style="mask-type:luminance"><g transform="scale(${1 / w} ${1 / h}) translate(${num(w / 2)} ${num(h / 2)})">${base}${[...kept, ...holes].map(one).join('')}</g></mask>`
}

/** A picture's size on the frame before its transform: fitted into it whole. */
export function fitted(picture: Picture | null, W: number, H: number): Picture {
  if (!picture || !(picture.w > 0 && picture.h > 0)) return { w: W, h: H }
  const k = Math.min(W / picture.w, H / picture.h)
  return { w: picture.w * k, h: picture.h * k }
}

/** The mask of a layer whose box is `size` project pixels large: the box's style, and the SVG to put anywhere in it. A
 *  shape being dragged is drawn where the drag has it. */
export function useShapeMask(layer: Pick<PlayerLayer, 'itemId' | 'shapes'>, size: Picture): { style: CSSProperties; svg: ReactNode } {
  const id = `ovs-shapes-${useId().replace(/[^\w-]/g, '')}`
  const draft = useCut((s) => (s.draft?.item === layer.itemId ? s.draft.shapes : undefined))
  const shapes = draft ?? layer.shapes
  if (!shapes || shapes.length === 0) return { style: {}, svg: null }
  return {
    style: { mask: `url(#${id})` },
    svg: <svg width="0" height="0" aria-hidden="true" style={{ position: 'absolute' }} dangerouslySetInnerHTML={{ __html: maskMarkup(id, shapes, size.w, size.h) }} />,
  }
}
