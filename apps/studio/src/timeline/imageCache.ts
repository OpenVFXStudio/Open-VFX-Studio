import type { AssetImages } from './draw'

const RETRY_MS = 5000

/** Thumbnails/waveforms per asset, keyed by the cache paths on the asset so they load once import jobs record them. */
export class ImageCache {
  private m = new Map<string, { key: string; ready: boolean; value: AssetImages; failedAt?: number }>()

  /** Returns the images once loaded; starts `load` when the key (thumbs|waveform paths) is new or changed. */
  get(assetId: string, key: string, load: (into: AssetImages) => Promise<void>, onDone: () => void): AssetImages | undefined {
    if (key === '|') return undefined // nothing generated yet; look again when the asset changes
    const have = this.m.get(assetId)
    // One that did not load (the core was busy or restarting) is asked for again; what there is of it shows meanwhile.
    const again = have?.key === key && have.failedAt !== undefined && Date.now() - have.failedAt > RETRY_MS
    if (have?.key === key && !again) return have.ready ? have.value : undefined
    const entry: { key: string; ready: boolean; value: AssetImages; failedAt?: number } = { key, ready: again, value: again ? have.value : {} }
    this.m.set(assetId, entry)
    void load(entry.value)
      .catch(() => void (entry.failedAt = Date.now()))
      .then(() => {
        if (this.m.get(assetId) !== entry) return // superseded by a newer key
        entry.ready = true
        onDone()
      })
    return again ? entry.value : undefined
  }
}

export const imageKey = (meta: Record<string, unknown>): string => `${typeof meta.thumbs === 'string' ? meta.thumbs : ''}|${typeof meta.waveform === 'string' ? meta.waveform : ''}`
