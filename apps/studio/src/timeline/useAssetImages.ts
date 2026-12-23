// The pictures and waveforms the clips are drawn with, loaded once per asset (imageCache.ts). `changed` counts up each
// time something more has arrived, so the canvas draws again.
import { useCallback, useRef, useState } from 'react'
import { assetUrl, getMediaToken, mediaUrl } from '../api'
import { noteTile } from '../shownSize'
import { useStudio } from '../store'
import { smallPicture, type AssetImages, type ThumbMeta } from './draw'
import { ImageCache, imageKey } from './imageCache'

/** A still picture is decoded once, this tall (CSS pixels), and drawn from that at every row height. */
const PICTURE_H = 96

/** A file OVS made for the asset; one that is not answered with is one that failed. */
const read = async (url: string): Promise<unknown> => {
  const r = await fetch(url)
  if (!r.ok) throw new Error(String(r.status))
  return r.json()
}

const sibling = (p: string, name: string) => (p.includes('/') ? p.slice(0, p.lastIndexOf('/') + 1) : '') + name

export function useAssetImages(): { images: (assetId: string) => AssetImages | undefined; changed: number } {
  const [changed, setChanged] = useState(0)
  const cache = useRef(new ImageCache())
  const images = useCallback((assetId: string): AssetImages | undefined => {
    const arrived = () => setChanged((n) => n + 1)
    const asset = useStudio.getState().project?.assets[assetId]
    if (!asset) return undefined
    // A picture with a thumbnail sheet draws its one tile along the clip, as a video does. One imported before
    // pictures had sheets draws itself, keyed by its file, so a replaced picture reloads.
    const picture = asset.kind === 'image' && !asset.missing && typeof asset.meta.thumbs !== 'string'
    return cache.current.get(
      assetId,
      picture ? `picture:${asset.path}` : imageKey(asset.meta),
      async (entry) => {
        const mt = await getMediaToken()
        const jobs: Promise<void>[] = []
        if (picture) {
          const img = new Image()
          img.onload = () =>
            void smallPicture(img, PICTURE_H * Math.max(1, window.devicePixelRatio || 1)).then((small) => {
              entry.picture = small
              arrived()
            })
          img.src = `${assetUrl(asset.id, 'original', mt)}&v=${encodeURIComponent(asset.path)}`
          entry.picture = img
        }
        const thumbs = asset.meta.thumbs
        if (typeof thumbs === 'string') {
          jobs.push(
            (async () => {
              const jsonPath = thumbs.replace(/\.[^./]+$/, '.json')
              const meta = (await read(mediaUrl(jsonPath, mt))) as ThumbMeta
              noteTile(thumbs, meta.tileWidth, meta.tileHeight)
              const sheets = meta.sheets.map((name) => {
                const img = new Image()
                img.onload = arrived
                img.src = mediaUrl(sibling(thumbs, name), mt)
                return img as CanvasImageSource
              })
              entry.thumbs = { meta, sheets }
            })(),
          )
        }
        const wf = asset.meta.waveform
        if (typeof wf === 'string') {
          jobs.push(
            (async () => {
              entry.peaks = ((await read(mediaUrl(wf, mt))) as { peaks: number[] }).peaks
            })(),
          )
        }
        const failed = (await Promise.allSettled(jobs)).find((r) => r.status === 'rejected')
        if (failed) throw failed.reason
      },
      arrived,
    )
  }, [])
  return { images, changed }
}
