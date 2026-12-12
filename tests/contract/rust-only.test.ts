// Contracts the Rust core keeps that the TypeScript core (deleted in plan 1b, Task 17) did not; they always run.
// P8: a missing tool is a clear `MissingTool` error / a failed job naming the tool — a deliberate tightening of the TS
// wire (which surfaced raw spawn errors), never a hang. P38: a CLI command that auto-starts a headless core leaves it
// running after the CLI exits.
import { spawnSync } from 'node:child_process'
import { existsSync, readFileSync } from 'node:fs'
import path from 'node:path'
import { afterAll, describe, expect, it } from 'vitest'
import { cleanupTmp, createProject, hasFfmpeg, hasFfprobe, human, makeMedia, mcpClient, rawRequest, runCli, skipUnless, startBinaryCore, tmpDir, TRANSFORM, until, type BinaryCore } from './harness.js'

afterAll(() => cleanupTmp())

const SCENE = `import { useFrame } from '@ovs/scene'
export default function Scene() {
  useFrame()
  return <div style={{ width: 100, height: 100, background: '#0f0' }} />
}
`

describe('rust-only: missing tools (P8)', () => {
  const cores: BinaryCore[] = []
  afterAll(async () => {
    for (const c of cores) await c.stop()
  })
  const start = async (env: Record<string, string>) => {
    const c = await startBinaryCore({ env })
    cores.push(c)
    return c
  }

  it.skipIf(skipUnless(hasFfmpeg, hasFfprobe))('OVS_FFMPEG pointing at a missing file: proxy job fails naming ffmpeg, /api/frame answers 500 MissingTool', async () => {
    const media = makeMedia(path.join(await tmpDir(), '내 영상 프로젝트'))
    const core = await start({ OVS_FFMPEG: path.join(await tmpDir(), 'no-such-ffmpeg.exe') })
    const { seqId, v1 } = await createProject(core, { width: 640, height: 360 })
    const imp = await core.api('POST', '/api/import', { paths: [media.mp4], actor: human })
    expect(imp.status, imp.text).toBe(200) // probing uses ffprobe, which is there
    const mp4 = imp.json.assets[0]
    const proxy = await until(
      'the proxy job to fail',
      async () => {
        const j = ((await core.api('GET', '/api/jobs')).json.jobs as any[]).find((x) => x.kind === 'proxy')
        if (j?.state === 'done') throw new Error('proxy job succeeded without ffmpeg')
        return j?.state === 'failed' ? j : false
      },
      30_000,
    )
    expect(proxy.error).toMatch(/ffmpeg/)
    const add = await core.api('POST', '/api/ops', { actor: human, ops: [{ op: 'addItem', sequence: seqId, track: v1, item: { id: 'f1', type: 'clip', start: 0, asset: mp4.id, in: 0, out: 60, volumeDb: 0, transform: { ...TRANSFORM } } }] })
    expect(add.status).toBe(200)
    const f = await core.api('GET', `/api/frame?sequence=${seqId}&at=10`)
    expect(f.status).toBe(500)
    expect(f.json.error.code).toBe('MissingTool')
    expect(f.json.error.message).toMatch(/ffmpeg/)
  }, 60_000)

  it.skipIf(skipUnless(hasFfmpeg))('OVS_FFPROBE pointing at a missing file: import answers 500 MissingTool naming ffprobe', async () => {
    const media = makeMedia(path.join(await tmpDir(), '내 영상 프로젝트'))
    const core = await start({ OVS_FFPROBE: path.join(await tmpDir(), 'no-such-ffprobe.exe') })
    await createProject(core)
    const imp = await core.api('POST', '/api/import', { paths: [media.mp4], actor: human })
    expect(imp.status).toBe(500)
    expect(imp.json.error.code).toBe('MissingTool')
    expect(imp.json.error.message).toMatch(/ffprobe/)
  }, 60_000)

  it.skipIf(skipUnless(hasFfmpeg))('OVS_CHROME pointing at a missing file: a scene frame answers 500 MissingTool naming chrome', async () => {
    const core = await start({ OVS_CHROME: path.join(await tmpDir(), 'no-such-chrome.exe') })
    const { v1 } = await createProject(core, { width: 640, height: 360 })
    const client = await mcpClient(core)
    try {
      for (const [name, args] of [
        ['write_scene', { path: 'box.tsx', source: SCENE }],
        ['add_scene', { src: 'scenes/box.tsx', track: v1, startSec: 0, durationSec: 2 }],
      ] as const) {
        const r = (await client.callTool({ name, arguments: args })) as { isError?: boolean; content: Array<{ text?: string }> }
        expect(r.isError ?? false, `${name}: ${r.content[0]?.text}`).toBe(false)
      }
      const f = await core.api('GET', '/api/frame?at=10')
      expect(f.status).toBe(500)
      expect(f.json.error.code).toBe('MissingTool')
      expect(f.json.error.message).toMatch(/chrome/i)
      // The MCP tool reports the same error as a tool error, not a hang.
      const g = (await client.callTool({ name: 'get_frame', arguments: { atSec: 0.5 } })) as { isError?: boolean; content: Array<{ text?: string }> }
      expect(g.isError).toBe(true)
      expect(g.content[0]?.text).toMatch(/^MissingTool: .*chrome/i)
    } finally {
      await client.close()
    }
  }, 60_000)
})

describe('rust-only: auto-started core (P38)', () => {
  it('`ovs new` starts a detached headless core, exits, and the core still answers /api/health', async () => {
    const home = await tmpDir('ovs-home-')
    const dir = path.join(await tmpDir('ovs-proj-'), '새 프로젝트')
    // OVS_PORT=0: never the default port (another core may own 47811 on this machine).
    const r = await runCli(['new', dir], home, { env: { OVS_PORT: '0' }, timeoutMs: 60_000 })
    expect(r.code, r.err).toBe(0)
    expect(r.out).toContain(`created`)
    const sess = JSON.parse(readFileSync(path.join(home, 'session.json'), 'utf8')) as { port: number; token: string; pid: number }
    try {
      expect(sess.port).not.toBe(47811)
      const health = await rawRequest(sess.port, { path: '/api/health', headers: { authorization: `Bearer ${sess.token}` } })
      expect(health.status).toBe(200)
      expect(existsSync(path.join(dir, 'project.json'))).toBe(true)
      // A second CLI command attaches to that same core.
      const tl = await runCli(['timeline'], home, { env: { OVS_PORT: '0' } })
      expect(tl.code, tl.err).toBe(0)
      expect(JSON.parse(readFileSync(path.join(home, 'session.json'), 'utf8')).pid).toBe(sess.pid)
    } finally {
      if (process.platform === 'win32') spawnSync('taskkill', ['/pid', String(sess.pid), '/t', '/f'], { windowsHide: true })
      else
        try {
          process.kill(sess.pid, 'SIGKILL')
        } catch {
          /* already gone */
        }
      await until('the core to stop', async () => (await rawRequest(sess.port, { path: '/api/health' }).catch(() => null)) === null, 10_000)
    }
  }, 90_000)
})
