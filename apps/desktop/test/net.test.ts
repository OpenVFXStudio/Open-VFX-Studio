// Scenes in the preview may use the internet over https and wss (the core's scene-page CSP). The shell also refuses
// such requests when they name this machine or the local network (motion graphics 2, goal 5).
import { describe, expect, it } from 'vitest'
import { isLocalWebUrl, refuseLocal } from '../src/net'

describe('isLocalWebUrl', () => {
  it('local names and addresses over https and wss', () => {
    for (const u of [
      'https://localhost:3000/x',
      'wss://LOCALHOST./ws',
      'https://app.localhost/',
      'https://127.0.0.1:8443/api',
      'wss://127.0.0.1/ws',
      'https://10.0.0.1/',
      'https://172.20.1.1/',
      'https://192.168.0.1/',
      'https://169.254.169.254/latest',
      'https://0.0.0.0/',
      'https://[::1]:8443/',
      'https://[fd00::1]/',
      'https://[fe80::1]/',
      'https://[::ffff:127.0.0.1]/',
      'https://router/',
      'https://nas.local/',
    ]) expect(isLocalWebUrl(u), u).toBe(true)
  })
  it('the same ranges as the render proxy: embedded IPv4, site-local, benchmarking, protocol assignments', () => {
    for (const u of [
      'https://[::127.0.0.1]/', // IPv4-compatible
      'https://[::c0a8:1]/', // IPv4-compatible 192.168.0.1, as URL writes it
      'https://[64:ff9b::7f00:1]/', // NAT64 127.0.0.1
      'https://[64:ff9b::10.0.0.1]/',
      'https://[2002:c0a8:1::]/', // 6to4 192.168.0.1
      'https://[fec0::1]/', // site-local
      'https://[0:0:0:0:0:0:0:1]/',
      'https://198.18.0.1/',
      'https://198.19.255.1/',
      'https://192.0.0.8/',
      'https://192.0.2.1/', // documentation
      'https://203.0.113.9/',
      'https://240.0.0.1/',
    ]) expect(isLocalWebUrl(u), u).toBe(true)
    for (const u of ['https://[64:ff9b::808:808]/', 'https://[2002:808:808::]/', 'https://198.20.0.1/', 'https://192.0.1.1/'])
      expect(isLocalWebUrl(u), u).toBe(false)
  })
  it('the internet, and anything that is not https or wss, passes this check', () => {
    for (const u of [
      'https://fonts.googleapis.com/css2?family=Inter',
      'https://cdn.jsdelivr.net/npm/three/build/three.module.js',
      'wss://echo.example.org/',
      'https://8.8.8.8/',
      'https://[2606:4700::1111]/',
      'devtools://devtools/bundled/x.html',
      'not a url',
    ]) expect(isLocalWebUrl(u), u).toBe(false)
  })
})

// Review fix: the preview's rule matches the render's. Any request (http, https, ws, wss; a frame navigating itself
// too) to this machine or the local network is refused, by name, literal address or what the name resolves to; only
// the core's own origin is let through.
describe('refuseLocal', () => {
  const core = 'http://127.0.0.1:47811'
  const dns = (map: Record<string, string[]>) => async (host: string) => {
    if (!(host in map)) throw new Error('no such host')
    return map[host]!
  }
  it('lets the core through and nothing else on this machine or the local network', async () => {
    const none = dns({})
    expect(await refuseLocal('http://127.0.0.1:47811/media/scene-page?x=1', core, none)).toBe(false)
    expect(await refuseLocal('ws://127.0.0.1:47811/api/events', core, none)).toBe(false)
    for (const u of ['http://127.0.0.1:9999/', 'http://192.168.0.10/admin', 'ws://localhost:3000/', 'https://router/', 'http://[::1]:47811/']) {
      expect(await refuseLocal(u, core, none), u).toBe(true)
    }
  })
  it("lets an effect host's own site through: one name under localhost at the core's port, over http", async () => {
    const none = dns({})
    expect(await refuseLocal('http://fx3k9a.localhost:47811/media/effect-host?mt=x', core, none)).toBe(false)
    for (const u of [
      'http://fx3k9a.localhost:9999/',
      'http://a.fx3k9a.localhost:47811/',
      'https://fx3k9a.localhost:47811/',
      'ws://fx3k9a.localhost:47811/api/events',
      'http://fx_3.localhost:47811/',
    ]) {
      expect(await refuseLocal(u, core, none), u).toBe(true)
    }
  })
  it('a public-looking name that resolves to a local address is refused (DNS rebinding)', async () => {
    const r = dns({ 'intranet.example.com': ['10.0.0.5'], 'cdn.example.com': ['151.101.1.1', '2606:4700::1'], 'mixed.example.com': ['8.8.8.8', '192.168.1.2'] })
    expect(await refuseLocal('https://intranet.example.com/x', core, r)).toBe(true)
    expect(await refuseLocal('https://mixed.example.com/x', core, r)).toBe(true)
    expect(await refuseLocal('https://cdn.example.com/three.js', core, r)).toBe(false)
    expect(await refuseLocal('https://unknown.example.com/', core, r)).toBe(false)
    expect(await refuseLocal('devtools://devtools/x.html', core, r)).toBe(false)
  })
})
