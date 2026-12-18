// The scene network rule in the shell (motion graphics 2, goal 5), matching the render's proxy
// (crates/ovs-render/src/scene/net.rs). Scenes in the preview may load from the internet over https and wss (the core's
// scene-page CSP). The shell refuses every request from the app's session, of any kind (http, https, ws, wss; a frame
// navigating itself too, which the CSP does not cover), to this machine or the local network: by name, by literal
// address, or by what the name resolves to (DNS rebinding). Only the core's own origin is let through.
import type { Session } from 'electron'

// The same ranges as the render proxy's is_private_ip (crates/ovs-render/src/scene/net.rs).
function privateV4(a: number[]): boolean {
  const [x, y, z] = a as [number, number, number]
  return (
    x === 0 || x === 10 || x === 127 || x >= 224 ||
    (x === 100 && y >= 64 && y < 128) ||
    (x === 169 && y === 254) ||
    (x === 172 && y >= 16 && y < 32) ||
    (x === 192 && y === 168) ||
    (x === 192 && y === 0 && (z === 0 || z === 2)) || // protocol assignments, documentation
    (x === 198 && (y === 18 || y === 19)) || // benchmarking
    (x === 198 && y === 51 && z === 100) ||
    (x === 203 && y === 0 && z === 113)
  )
}

/** An IPv6 address's eight 16-bit groups (a trailing dotted IPv4 counts as two), or null when it is not one. */
function segments(h: string): number[] | null {
  let s = h.replace(/%.*$/, '')
  const v4 = s.match(/^(.*:)(\d+)\.(\d+)\.(\d+)\.(\d+)$/)
  if (v4) {
    const b = v4.slice(2).map(Number)
    if (b.some((n) => n > 255)) return null
    s = `${v4[1]}${((b[0]! << 8) | b[1]!).toString(16)}:${((b[2]! << 8) | b[3]!).toString(16)}`
  }
  const halves = s.split('::')
  if (halves.length > 2) return null
  const part = (p: string) => (p === '' ? [] : p.split(':'))
  const head = part(halves[0]!), tail = halves.length === 2 ? part(halves[1]!) : []
  const fill = 8 - head.length - tail.length
  if (halves.length === 2 ? fill < 1 : fill !== 0) return null
  const groups = [...head, ...Array<string>(halves.length === 2 ? fill : 0).fill('0'), ...tail]
  if (groups.some((g) => !/^[0-9a-f]{1,4}$/.test(g))) return null
  return groups.map((g) => parseInt(g, 16))
}

function privateV6(h: string): boolean {
  const s = segments(h)
  if (!s) return false
  const embedded = (hi: number, lo: number) => privateV4([hi >> 8, hi & 255, lo >> 8, lo & 255])
  const zero = (from: number, to: number) => s.slice(from, to).every((g) => g === 0)
  // IPv4-mapped (::ffff:a.b.c.d), IPv4-compatible (::a.b.c.d, which includes :: and ::1), NAT64 (64:ff9b::/96).
  if (zero(0, 5) && (s[5] === 0xffff || s[5] === 0)) return (zero(0, 7) && s[7]! <= 1) || embedded(s[6]!, s[7]!)
  if (s[0] === 0x64 && s[1] === 0xff9b && zero(2, 6)) return embedded(s[6]!, s[7]!)
  if (s[0] === 0x2002) return embedded(s[1]!, s[2]!) // 6to4
  const first = s[0]!
  return (
    (first & 0xfe00) === 0xfc00 || // unique local
    (first & 0xffc0) === 0xfe80 || // link-local
    (first & 0xffc0) === 0xfec0 || // site-local
    (first & 0xff00) === 0xff00 // multicast
  )
}

const WEB = new Set(['http:', 'https:', 'ws:', 'wss:'])

/** An address on this machine or the local network (or not on the public internet). */
export function isPrivateAddress(address: string): boolean {
  const a = address.toLowerCase().replace(/^\[|\]$/g, '')
  const v4 = a.match(/^(\d+)\.(\d+)\.(\d+)\.(\d+)$/)
  if (v4) return privateV4(v4.slice(1).map(Number))
  return a.includes(':') ? privateV6(a) : false
}

/** A web URL (http, https, ws, wss) whose host is this machine or the local network, by name or literal address. */
export function isLocalWebUrl(url: string): boolean {
  let u: URL
  try {
    u = new URL(url)
  } catch {
    return false
  }
  if (!WEB.has(u.protocol)) return false
  const host = u.hostname.toLowerCase().replace(/\.$/, '')
  if (host.startsWith('[')) return privateV6(host.slice(1, -1))
  const v4 = host.match(/^(\d+)\.(\d+)\.(\d+)\.(\d+)$/)
  if (v4) return privateV4(v4.slice(1).map(Number))
  return (
    host === 'localhost' ||
    !host.includes('.') ||
    ['.localhost', '.local', '.lan', '.internal', '.home.arpa'].some((s) => host.endsWith(s))
  )
}

/** Looks a host name up: its addresses. */
export type Resolve = (host: string) => Promise<string[]>

const hostPort = (u: URL) => `${u.hostname}:${u.port || (u.protocol === 'https:' || u.protocol === 'wss:' ? '443' : '80')}`

/**
 * An effect host's own site at the core (`http://<label>.localhost:<core port>`, the core's `effect_site_ok`): the
 * preview puts each set of effect pages on one so it gets a renderer process of its own. Chromium sends `*.localhost`
 * to this machine itself.
 */
function effectSite(u: URL, coreOrigin: string): boolean {
  if (!coreOrigin || u.protocol !== 'http:') return false
  const core = new URL(coreOrigin)
  const m = /^([a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)\.localhost$/.exec(u.hostname)
  return !!m && (u.port || '80') === (core.port || '80')
}

/** Whether to cancel a request: one to this machine or the local network, other than to the core (`coreOrigin`, or
 *  an effect host's site at it). */
export async function refuseLocal(url: string, coreOrigin: string, resolve: Resolve): Promise<boolean> {
  let u: URL
  try {
    u = new URL(url)
  } catch {
    return false
  }
  if (!WEB.has(u.protocol)) return false
  if (coreOrigin && hostPort(u) === hostPort(new URL(coreOrigin))) return false
  if (effectSite(u, coreOrigin)) return false
  if (isLocalWebUrl(url)) return true
  const host = u.hostname.replace(/\.$/, '')
  if (/^\d+\.\d+\.\d+\.\d+$/.test(host) || host.startsWith('[')) return false
  try {
    return (await resolve(host)).some(isPrivateAddress)
  } catch {
    return false
  }
}

/** Cancels every request from this session to this machine or the local network, the core (`coreOrigin()`) excepted. */
export function blockLocalWeb(session: Session, coreOrigin: () => string): void {
  const resolve: Resolve = async (host) => (await session.resolveHost(host)).endpoints.map((e) => e.address)
  session.webRequest.onBeforeRequest({ urls: ['http://*/*', 'https://*/*', 'ws://*/*', 'wss://*/*'] }, (d, done) => {
    void refuseLocal(d.url, coreOrigin(), resolve).then(
      (cancel) => done({ cancel }),
      () => done({}),
    )
  })
}
