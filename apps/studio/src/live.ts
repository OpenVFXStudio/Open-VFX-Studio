// Live sync: connects to WS /api/events, feeds events into the store, reconnects with backoff and
// reloads the full state after every (re)connect so nothing missed while offline is lost.
import { eventsUrl } from './api'
import { tellAtWork } from './atWork'
import type { CoreEvent, StudioState } from './store'
import type { StoreApi } from 'zustand'

export function connectLive(store: StoreApi<StudioState>, url: () => string = eventsUrl): () => void {
  let ws: WebSocket | null = null
  let stopped = false
  let delay = 500
  let timer: ReturnType<typeof setTimeout> | undefined
  const open = () => {
    ws = new WebSocket(url())
    ws.onopen = () => {
      delay = 500
      // role 'ui': the studio listens; it is never counted as a connected agent (C1).
      ws?.send(JSON.stringify({ type: 'hello', client: 'studio', role: 'ui' }))
      void store.getState().load().catch(() => undefined)
    }
    ws.onmessage = (m) => {
      try {
        store.getState().handleEvent(JSON.parse(String(m.data)) as CoreEvent)
      } catch {
        /* ignore junk */
      }
    }
    ws.onclose = () => {
      if (stopped) return
      timer = setTimeout(open, delay)
      delay = Math.min(delay * 2, 8000)
    }
  }
  open()
  const quiet = tellAtWork(store, (m) => {
    if (ws?.readyState === WebSocket.OPEN) ws.send(m)
  })
  return () => {
    stopped = true
    quiet()
    clearTimeout(timer)
    ws?.close()
  }
}
