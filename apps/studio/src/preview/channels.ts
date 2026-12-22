// How many channels a file's sound has. The render spreads one channel over left and right at -3 dB each, a browser
// plays it at full level on both, so the preview has to know (@ovs/project levels.ts `channelGain`). The core reads it
// from the file (GET /api/audio/channels), once per file.
import { useEffect, useSyncExternalStore } from 'react'
import { api } from '../api'
import { useStudio } from '../store'

const known = new Map<string, number | null>()
const asked = new Set<string>()
const listeners = new Set<() => void>()
const listen = (f: () => void) => {
  listeners.add(f)
  return () => void listeners.delete(f)
}

/** The asset's channels, once they are known; undefined until then, without sound, and for no asset. */
export function useChannels(asset: string | null): number | undefined {
  const a = useStudio((s) => (asset ? s.project?.assets[asset] : undefined))
  // A relinked asset is another file.
  const key = a?.hasAudio ? `${a.id}\n${a.path}` : null
  const n = useSyncExternalStore(listen, () => (key ? known.get(key) : undefined))
  useEffect(() => {
    if (!key || !a || asked.has(key)) return
    asked.add(key)
    api
      .get<{ channels: number | null }>(`/api/audio/channels?asset=${encodeURIComponent(a.id)}`)
      .then((r) => {
        known.set(key, r.channels)
        for (const f of listeners) f()
      })
      .catch(() => asked.delete(key))
  }, [key, a])
  return n ?? undefined
}

/** Tests: nothing known. */
export function forgetChannels(): void {
  known.clear()
  asked.clear()
}
