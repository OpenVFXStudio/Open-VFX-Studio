// HTTP client for the local core. The API token comes from the page URL (`?token=`) once, is kept in
// sessionStorage and removed from the address bar; every request sends it as a Bearer header.
const KEY = 'ovs.token'

export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly error: { code: string; message: string; item?: string; url?: string; settings?: string; name?: string; needGb?: number; freeGb?: number; python?: boolean; missing?: unknown; modelName?: string; download?: { gb: number; packagesGb: number; more?: boolean } },
  ) {
    super(`${status} ${error.code}: ${error.message}`)
  }
}

export interface Api {
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  get<T = any>(path: string): Promise<T>
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  post<T = any>(path: string, body?: unknown): Promise<T>
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  put<T = any>(path: string, body?: unknown): Promise<T>
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  delete<T = any>(path: string, body?: unknown): Promise<T>
}

/** Reads `?token=` (and stores it), else the stored token. Strips the token from the address bar. */
export function resolveToken(loc: Location = window.location, hist: History = window.history, store: Storage = window.sessionStorage): string | null {
  const url = new URL(loc.href)
  const fromUrl = url.searchParams.get('token')
  if (fromUrl) {
    try {
      store.setItem(KEY, fromUrl)
    } catch {
      /* storage blocked: the token only lives for this page load */
    }
    url.searchParams.delete('token')
    hist.replaceState(null, '', url.pathname + url.search + url.hash)
    return fromUrl
  }
  try {
    return store.getItem(KEY)
  } catch {
    return null
  }
}

let token: string | null | undefined
export function getToken(): string | null {
  if (token === undefined) token = resolveToken()
  return token
}

/** The page is closing: what it still sends (words that were in a field) has to outlive it. */
let closing = false
if (typeof window !== 'undefined') window.addEventListener('beforeunload', () => (closing = true), true)
/** The most a request that outlives its page may carry (the browser's limit is 64 KB for all of them). */
const KEEP_MAX = 30_000

async function call<T>(method: 'GET' | 'POST' | 'PUT' | 'DELETE', path: string, body?: unknown): Promise<T> {
  const sent = body === undefined ? undefined : JSON.stringify(body)
  const res = await fetch(path, {
    method,
    headers: { authorization: `Bearer ${getToken() ?? ''}`, ...(body !== undefined ? { 'content-type': 'application/json' } : {}) },
    ...(sent !== undefined ? { body: sent } : {}),
    ...(closing && (sent?.length ?? 0) < KEEP_MAX ? { keepalive: true } : {}),
  })
  const text = await res.text()
  let json: unknown = null
  try {
    json = text ? JSON.parse(text) : null
  } catch {
    /* non-JSON body */
  }
  if (!res.ok) {
    const e = (json as { error?: { code: string; message: string; item?: string; url?: string; settings?: string } } | null)?.error
    throw new ApiError(res.status, e ?? { code: 'Http', message: text || res.statusText })
  }
  return json as T
}

export const api: Api = {
  get: (path) => call('GET', path),
  post: (path, body) => call('POST', path, body ?? {}),
  put: (path, body) => call('PUT', path, body ?? {}),
  delete: (path, body) => call('DELETE', path, body ?? {}),
}

let mediaToken: Promise<string> | null = null
/** The /media-only token (R25), fetched once from the authenticated session route. */
export function getMediaToken(a: Api = api): Promise<string> {
  if (!mediaToken) {
    mediaToken = a.get<{ mediaToken: string }>('/api/session').then((r) => r.mediaToken)
    mediaToken.catch(() => (mediaToken = null))
  }
  return mediaToken
}

/** URL for a project-relative media file (spaces and non-ASCII safe), carrying the media token. */
export function mediaUrl(relPath: string, mt: string): string {
  return `/media/${relPath.split(/[\\/]/).filter(Boolean).map(encodeURIComponent).join('/')}?mt=${encodeURIComponent(mt)}`
}

/** URL for an imported asset by id (I2): works for media outside the project folder too. */
export function assetUrl(assetId: string, variant: 'original' | 'proxy', mt: string): string {
  return `/media/asset/${encodeURIComponent(assetId)}?variant=${variant}&mt=${encodeURIComponent(mt)}`
}

/** WebSocket URL for live events (browsers cannot set headers on a WS, so the token goes in the query). */
export function eventsUrl(loc: Location = window.location): string {
  return `${loc.protocol === 'https:' ? 'wss' : 'ws'}://${loc.host}/api/events?token=${encodeURIComponent(getToken() ?? '')}`
}
