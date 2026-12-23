// How large a file's picture is shown. An asset has the size it is stored at: a phone's upright video is stored on its side.
import { create } from 'zustand'
import type { Asset } from '@ovs/project'

export type Picture = { w: number; h: number }

/** The size of one thumbnail by the path of its sheet, noted as sheets load: made upright, so it tells how a video is turned. */
export const useTiles = create<Record<string, Picture>>(() => ({}))
export function noteTile(sheet: string, w: number, h: number): void {
  const was = useTiles.getState()[sheet]
  if (w > 0 && h > 0 && (was?.w !== w || was.h !== h)) useTiles.setState({ [sheet]: { w, h } })
}

/**
 * The picture as shown, in the source pixels the render crops: the asset's size, the other way round when the loaded
 * media is (a phone video keeps its coded size on the asset, ffprobe's width/height with only a `rotated` flag, while
 * the browser and the render show it autorotated; a proxy is smaller but turned the same), and wider or higher when its
 * pixels are not square (HDV: stored 1440x1080, shown 1920x1080), which the media's shape tells. No media size yet, or a
 * square on either side: the asset's. No asset size: the media's own. `rounded`: how far a small copy's rounded sides may
 * put its shape off.
 */
export function shownPicture(asset: Picture | null, media: Picture | null, rounded = 0.02): Picture | null {
  const loaded = media && media.w > 0 && media.h > 0 ? media : null
  if (!asset) return loaded
  if (!loaded || asset.w === asset.h || loaded.w === loaded.h) return asset
  const { w, h } = asset.w > asset.h !== loaded.w > loaded.h ? { w: asset.h, h: asset.w } : asset
  const wider = loaded.w / loaded.h / (w / h)
  if (Math.abs(wider - 1) < rounded) return { w, h }
  const even = (v: number) => Math.floor(v / 2 + 0.5) * 2
  return wider > 1 ? { w: even(w * wider), h } : { w, h: even(h / wider) }
}

/** The size `asset` is shown at, as far as its thumbnails have told; null without a size. */
export function shownSize(asset: Pick<Asset, 'width' | 'height' | 'meta'> | undefined): Picture | null {
  if (!asset?.width || !asset.height) return null
  const sheet = asset.meta.thumbs
  const tile = typeof sheet === 'string' ? (useTiles.getState()[sheet] ?? null) : null
  return shownPicture({ w: asset.width, h: asset.height }, tile, tile ? 0.02 + 1 / tile.h : undefined)
}

/** Its own pixels, the way up it is shown. */
export function uprightSize(asset: Pick<Asset, 'width' | 'height' | 'meta'>): Picture | null {
  const shown = shownSize(asset)
  if (!shown || !asset.width || !asset.height) return null
  const turned = asset.width > asset.height !== shown.w > shown.h && shown.w !== shown.h && asset.width !== asset.height
  return turned ? { w: asset.height, h: asset.width } : { w: asset.width, h: asset.height }
}
