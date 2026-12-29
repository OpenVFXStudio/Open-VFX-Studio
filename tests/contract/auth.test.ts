import { mkdirSync, writeFileSync, existsSync } from 'node:fs'
import path from 'node:path'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import { addFakeAsset, cleanupTmp, createProject, fakeAsset, human, startBinaryCore, tmpDir, wsStatus, type BinaryCore } from './harness.js'

let core: BinaryCore
let dir: string

beforeAll(async () => {
  core = await startBinaryCore()
  ;({ dir } = await createProject(core))
  await addFakeAsset(core)
})
afterAll(async () => {
  await core.stop()
  cleanupTmp()
})

describe('auth: API token, Host check, deny by default', () => {
  it('rejects a missing or wrong token on /api and unknown paths with 401', async () => {
    for (const p of ['/api/health', '/api/project', '/api/jobs', '/nowhere', '/api/nope']) {
      const r = await core.raw({ path: p })
      expect(r.status, p).toBe(401)
      expect(r.json.error.code).toBe('Unauthorized')
    }
    expect((await core.raw({ path: '/api/health', headers: { authorization: 'Bearer nope' } })).status).toBe(401)
    expect((await core.raw({ path: '/api/health', headers: { authorization: core.token } })).status).toBe(401)
    expect((await core.raw({ method: 'POST', path: '/api/ops', body: { actor: human, ops: [] } })).status).toBe(401)
    const ok = await core.api('GET', '/api/health')
    expect(ok.status).toBe(200)
    expect(ok.json.ok).toBe(true)
  })

  it('answers a foreign Host header (DNS rebinding) with 421', async () => {
    const bearer = { authorization: `Bearer ${core.token}` }
    expect((await core.raw({ path: '/api/health', headers: { ...bearer, host: `evil.example:${core.port}` } })).status).toBe(421)
    expect((await core.raw({ path: '/api/health', headers: { ...bearer, host: '127.0.0.1:1' } })).status).toBe(421)
    expect((await core.raw({ path: '/api/health', headers: { ...bearer, host: `localhost:${core.port}` } })).status).toBe(200)
    expect((await core.raw({ path: '/api/health', headers: { ...bearer, host: `127.0.0.1:${core.port}` } })).status).toBe(200)
  })

  it('decides on the matched route: percent-encoded /api and /media paths still need a token', async () => {
    const fresh = path.join(await tmpDir(), 'p')
    expect((await core.raw({ path: '/%61pi/project' })).status).toBe(401)
    expect((await core.raw({ path: '/%61pi/health' })).status).toBe(401)
    expect((await core.raw({ method: 'POST', path: '/%61pi/project/create', body: { dir: fresh, name: 'x' } })).status).toBe(401)
    expect(existsSync(path.join(fresh, 'project.json'))).toBe(false)
    expect((await core.raw({ path: '/%6dedia/project.json' })).status).toBe(401)
    expect((await core.raw({ path: '/%61pi/events' })).status).toBe(401)
    expect((await core.raw({ path: '/%61pi/health', headers: { authorization: `Bearer ${core.token}` } })).status).toBe(200)
  })

  it('refuses a WebSocket without the token, with a wrong token, or via an encoded path', async () => {
    expect(await wsStatus(core.port, '/api/events')).toBe(401)
    expect(await wsStatus(core.port, '/api/events?token=nope')).toBe(401)
    expect(await wsStatus(core.port, `/api/events?mt=${core.mediaToken}`)).toBe(401)
    expect(await wsStatus(core.port, '/%61pi/events')).toBe(401)
    expect(await wsStatus(core.port, `/api/events?token=${core.token}`)).toBe(101)
  })

  it('keeps the API token and the media token apart', async () => {
    writeFileSync(path.join(dir, 'm.txt'), 'media')
    expect(core.mediaToken).toMatch(/^[0-9a-f]{64}$/)
    expect(core.mediaToken).not.toBe(core.token)
    // /api/session hands the media token to an API-token holder.
    expect((await core.api('GET', '/api/session')).json).toEqual({ mediaToken: core.mediaToken })
    expect((await core.raw({ path: '/media/m.txt' })).status).toBe(401)
    expect((await core.raw({ path: '/media/m.txt', headers: { authorization: `Bearer ${core.token}` } })).status).toBe(401)
    expect((await core.raw({ path: `/media/m.txt?token=${core.token}` })).status).toBe(401)
    expect((await core.raw({ path: `/media/m.txt?mt=${core.token}` })).status).toBe(401)
    expect((await core.raw({ path: '/api/health', headers: { authorization: `Bearer ${core.mediaToken}` } })).status).toBe(401)
    expect((await core.raw({ path: `/api/health?mt=${core.mediaToken}` })).status).toBe(401)
    expect((await core.raw({ path: `/api/health?token=${core.token}` })).status).toBe(401)
    const viaQuery = await core.media('/media/m.txt')
    expect(viaQuery.status).toBe(200)
    expect(viaQuery.text).toBe('media')
    // A valid ?mt= sets a Path=/media HttpOnly SameSite=Strict cookie that then authenticates GETs.
    const setCookie = String(viaQuery.headers['set-cookie'])
    expect(setCookie).toMatch(/Path=\/media/i)
    expect(setCookie).toMatch(/HttpOnly/i)
    expect(setCookie).toMatch(/SameSite=Strict/i)
    const viaCookie = await core.raw({ path: '/media/m.txt', headers: { cookie: setCookie.split(';')[0]! } })
    expect(viaCookie.status).toBe(200)
  })

  it('serves project media with range requests and refuses traversal', async () => {
    writeFileSync(path.join(dir, 'r.txt'), '0123456789')
    const part = await core.media('/media/r.txt', { range: 'bytes=2-5' })
    expect(part.status).toBe(206)
    expect(part.text).toBe('2345')
    expect(part.headers['content-range']).toBe('bytes 2-5/10')
    expect(part.headers['accept-ranges']).toBe('bytes')
    expect((await core.media('/media/r.txt', { range: 'bytes=50-60' })).status).toBe(416)
    expect((await core.media('/media/..%2f..%2fsession.json')).status).toBeGreaterThanOrEqual(400)
    expect((await core.media('/media/nope.txt')).status).toBe(404)
    expect((await core.media('/media/%2e%2e/%2e%2e/etc/passwd')).status).toBeGreaterThanOrEqual(400)
  })
})

describe('auth: /media/asset by id', () => {
  let outside: string
  beforeAll(async () => {
    outside = path.join(await tmpDir(), '바깥 clip.mp4')
    writeFileSync(outside, 'ORIGINAL-BYTES')
    const r = await core.api('POST', '/api/ops', { actor: human, ops: [{ op: 'addAsset', asset: fakeAsset('ext', { path: outside }) }] })
    expect(r.status).toBe(200)
  })

  it('serves an asset that lives outside the project, with no ACAO header and nosniff', async () => {
    const r = await core.media('/media/asset/ext')
    expect(r.status).toBe(200)
    expect(r.text).toBe('ORIGINAL-BYTES')
    expect(r.headers['content-type']).toBe('video/mp4')
    expect(r.headers['access-control-allow-origin']).toBeUndefined()
    expect(r.headers['x-content-type-options']).toBe('nosniff')
    expect((await core.raw({ path: '/media/asset/ext' })).status).toBe(401)
    expect((await core.raw({ path: '/media/asset/ext', headers: { authorization: `Bearer ${core.token}` } })).status).toBe(401)
    const part = await core.media('/media/asset/ext', { range: 'bytes=0-7' })
    expect(part.status).toBe(206)
    expect(part.text).toBe('ORIGINAL')
  })

  it('refuses any foreign or opaque Origin with 403 and allows the core own origins and no Origin', async () => {
    for (const origin of ['null', 'http://evil.example', 'http://127.0.0.1:1']) {
      const r = await core.media('/media/asset/ext', { origin })
      expect(r.status, origin).toBe(403)
      expect(r.json.error.code).toBe('Forbidden')
      expect(r.headers['access-control-allow-origin']).toBeUndefined()
    }
    expect((await core.media('/media/asset/ext', { origin: `http://127.0.0.1:${core.port}` })).status).toBe(200)
    expect((await core.media('/media/asset/ext', { origin: `http://localhost:${core.port}`, host: `localhost:${core.port}` })).status).toBe(200)
    expect((await core.media('/media/asset/ext')).status).toBe(200)
  })

  it('answers 404 for unknown ids, a missing proxy, and prototype-ish ids; never serves the OVS home', async () => {
    expect((await core.media('/media/asset/av?variant=proxy')).status).toBe(404)
    for (const id of ['nope', '..', '__proto__', 'constructor', encodeURIComponent('../secret')]) expect((await core.media(`/media/asset/${id}`)).status, id).toBe(404)
    const secret = path.join(core.home, 'session.json')
    expect(existsSync(secret)).toBe(true)
    const r = await core.api('POST', '/api/ops', { actor: human, ops: [{ op: 'addAsset', asset: fakeAsset('sec', { path: secret }) }] })
    expect(r.status).toBe(200)
    expect((await core.media('/media/asset/sec')).status).toBe(404)
  })

  it('gives project-relative media the permissive CORS header (scenes fetch it from an opaque origin)', async () => {
    writeFileSync(path.join(dir, 'a.txt'), 'x')
    const r = await core.media('/media/a.txt')
    expect(r.headers['access-control-allow-origin']).toBe('*')
    expect(r.headers['x-content-type-options']).toBe('nosniff')
    expect(r.headers['content-security-policy']).toBeUndefined()
  })
})

describe('auth: CSP and nosniff on active content', () => {
  const html = '<!doctype html><html><head></head><body>hi</body></html>'

  it('puts the sandbox + network lockdown CSP on scene-page, project .html and .svg, and nosniff on all', async () => {
    mkdirSync(path.join(dir, 'scenes'), { recursive: true })
    writeFileSync(path.join(dir, 'scenes', 'plain.html'), html)
    writeFileSync(path.join(dir, 'a.svg'), '<svg xmlns="http://www.w3.org/2000/svg"/>')
    const own = `http://127.0.0.1:${core.port}`
    const lock =
      `default-src 'none'; script-src 'unsafe-inline' ${own}/media/; style-src 'unsafe-inline' ${own}/media/; img-src ${own}/media/ data: blob:; ` +
      `media-src ${own}/media/ data: blob:; font-src ${own}/media/ data:; connect-src ${own}/media/; form-action 'none'; base-uri 'none'`
    // The scene page may also load from the internet over https and wss (motion graphics 2), never plain http.
    const scene =
      `default-src 'none'; script-src 'unsafe-inline' ${own}/media/ https:; style-src 'unsafe-inline' ${own}/media/ https:; img-src ${own}/media/ data: blob: https:; ` +
      `media-src ${own}/media/ data: blob: https:; font-src ${own}/media/ data: https:; connect-src ${own}/media/ https: wss:; form-action 'none'; base-uri 'none'`
    for (const [url, want] of [['/media/scene-page?src=scenes/plain.html', scene], ['/media/scenes/plain.html', lock], ['/media/a.svg', lock]] as const) {
      const r = await core.media(url)
      expect(r.status, url).toBe(200)
      const csp = String(r.headers['content-security-policy'])
      expect(csp, url).toContain('sandbox allow-scripts')
      expect(csp, url).toContain(want)
      expect(r.headers['x-content-type-options'], url).toBe('nosniff')
    }
  })

  it('applies the same headers when the /media prefix is percent-encoded', async () => {
    for (const url of ['/%6Dedia/scenes/plain.html', '/%6Dedia/scene-page?src=scenes/plain.html']) {
      const r = await core.media(url)
      expect(r.status, url).toBe(200)
      expect(String(r.headers['content-security-policy']), url).toContain("sandbox allow-scripts; default-src 'none'")
      expect(r.headers['x-content-type-options'], url).toBe('nosniff')
    }
    expect((await core.raw({ path: '/%6Dedia/scenes/plain.html' })).status).toBe(401)
  })

  it('serves the scene page with the /media/ asset base and a postMessage seek bridge, and refuses paths outside the project', async () => {
    const r = await core.media('/media/scene-page?src=scenes/plain.html')
    expect(r.status).toBe(200)
    expect(String(r.headers['content-type'])).toContain('text/html')
    // The page comes as text, written once what it is made of is there (open_when_ready.js).
    const page = JSON.parse(/\novsOpenWhenReady\((.*)\)<\/script>/.exec(r.text)![1]!) as string
    expect(page).toContain(`globalThis.__OVS_ASSET_BASE__="http://127.0.0.1:${core.port}/media/"`)
    expect(page).toContain('window.__ovs.seek')
    expect(page).toContain("'ovs:seek'")
    expect((await core.media('/media/scene-page?src=../x.html')).status).toBe(403)
  })
})
