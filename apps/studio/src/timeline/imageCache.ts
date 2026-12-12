import type { AssetImages } from './draw'

/** Thumbnails/waveforms per asset, keyed by the cache paths on the asset so they load once import jobs record them. */
export class ImageCache {
  private m = new Map<string, { key: string; ready: boolean; value: AssetImages }>()

  /** Returns the images once loaded; starts `load` when the key (thumbs|waveform paths) is new or changed. */
  get(assetId: string, key: string, load: (into: AssetImages) => Promise<void>, onDone: () => void): AssetImages | undefined {
    if (key === '|') return undefined // nothing generated yet; look again when the asset changes
    const have = this.m.get(assetId)
    if (have?.key === key) return have.ready ? have.value : undefined
    const entry = { key, ready: false, value: {} as AssetImages }
    this.m.set(assetId, entry)
    void load(entry.value)
      .catch(() => undefined)
      .then(() => {
        if (this.m.get(assetId) !== entry) return // superseded by a newer key
        entry.ready = true
        onDone()
      })
    return undefined
  }
}

export const imageKey = (meta: Record<string, unknown>): string => `${typeof meta.thumbs === 'string' ? meta.thumbs : ''}|${typeof meta.waveform === 'string' ? meta.waveform : ''}`
