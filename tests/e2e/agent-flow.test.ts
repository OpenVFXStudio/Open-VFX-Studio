// End-to-end agent flow, black box: `$OVS_BIN core` (HTTP) + `$OVS_BIN mcp` (MCP over stdio, what Claude Code runs).
// No imports from @ovs/*: runs against `$OVS_BIN` (default: the Rust release build, see tests/contract/global-setup.ts).
import { existsSync } from 'node:fs'
import { readFile } from 'node:fs/promises'
import path from 'node:path'
import type { Client } from '@modelcontextprotocol/sdk/client/index.js'
import { LoggingMessageNotificationSchema } from '@modelcontextprotocol/sdk/types.js'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import {
  cleanupTmp, FIXTURES, hasChrome, hasFfmpeg, hasFfprobe, hasH264Encoder, mcpClient, probeDuration, skipUnless, startBinaryCore, tmpDir, until, type BinaryCore,
} from '../contract/harness.js'

const ROOT = path.join(import.meta.dirname, '..', '..')
// The guide's code examples live in its topic files (playbooks/guide).
const SCENES_GUIDE = path.join(ROOT, 'playbooks', 'guide', 'scenes-react.md')

function examples(md: string): Record<string, string> {
  const out: Record<string, string> = {}
  for (const m of md.matchAll(/<!-- example:(\S+) -->\r?\n```\w+\r?\n([\s\S]*?)\r?\n```/g)) out[m[1]!] = m[2]!
  return out
}

describe.skipIf(skipUnless(hasFfmpeg, hasFfprobe, hasChrome, hasH264Encoder))('agent flow (MCP client -> `ovs mcp` -> core)', () => {
  let core: BinaryCore
  let client: Client | undefined

  beforeAll(async () => {
    core = await startBinaryCore()
  })
  afterAll(async () => {
    await client?.close()
    await core?.stop()
    cleanupTmp()
  })

  it('imports, edits in a run, takes a comment, renders and undoes', async () => {
    const http = async (method: 'GET' | 'POST', url: string, body?: unknown) => {
      const r = await core.api(method, url, body)
      return { status: r.status, json: r.json }
    }
    const work = await tmpDir('ovs-e2e-')
    const dir = path.join(work, 'proj')
    expect((await http('POST', '/api/project/create', { dir, name: 'E2E' })).status).toBe(200)

    // The MCP client (what Claude Code is) talks to `ovs mcp`, which talks to the core of the same OVS_HOME.
    client = await mcpClient(core, { name: 'claude-e2e' })
    const logs: string[] = []
    client.setNotificationHandler(LoggingMessageNotificationSchema, (n) => {
      logs.push(String(n.params.data))
    })
    const c0 = client
    const tool = async (name: string, args: Record<string, unknown> = {}) => {
      const r = (await c0.callTool({ name, arguments: args })) as { isError?: boolean; content: Array<{ type: string; text?: string; data?: string }> }
      const text = r.content.find((c) => c.type === 'text')?.text ?? ''
      expect(r.isError ?? false, `${name}: ${text}`).toBe(false)
      return { text, content: r.content, json: () => JSON.parse(text) }
    }
    const jobDone = (id: string) =>
      until(`job ${id}`, async () => {
        const j = (await tool('get_job', { id })).json()
        if (j.state === 'failed' || j.state === 'cancelled') throw new Error(`job ${id} ${j.state}: ${(j.log ?? []).join('\n')}`)
        return j.state === 'done' ? j : undefined
      }, 120_000)

    // import media, wait for the proxy job
    const imp = (await tool('import_media', { paths: [path.join(FIXTURES, 'bars-5s.mp4'), path.join(FIXTURES, 'tone-3s.wav')] })).json()
    expect(imp.assets).toHaveLength(2)
    const bars = imp.assets.find((a: any) => a.kind === 'video')
    expect(bars).toBeTruthy()
    await until('proxy', async () => {
      const jobs = (await http('GET', '/api/jobs')).json.jobs as Array<{ kind: string; state: string }>
      const proxies = jobs.filter((j) => j.kind === 'proxy')
      if (proxies.some((j) => j.state === 'failed')) throw new Error('proxy job failed')
      return proxies.length > 0 && proxies.every((j) => j.state === 'done')
    }, 120_000)

    const proj = (await tool('get_project')).json()
    const seqId: string = proj.project.mainSequence
    const timeline = async () => (await tool('get_timeline')).json()
    const v1: string = (await timeline()).tracks.find((t: any) => t.kind === 'video').id

    // the agent's run
    const run = (await tool('begin_run', { description: 'rough cut with title' })).json()
    await tool('add_clip', { asset: bars.id, track: v1, startSec: 0, inSec: 0, outSec: 3 })
    await tool('add_clip', { asset: bars.id, track: v1, startSec: 3, inSec: 0, outSec: 2 })
    await tool('apply_ops', { ops: [{ op: 'addTrack', sequence: seqId, kind: 'video', name: 'V2', id: 'v2-e2e' }] })
    const title = examples(await readFile(SCENES_GUIDE, 'utf8'))['title-card.tsx']
    expect(title).toBeTruthy()
    await tool('write_scene', { path: 'title.tsx', source: title })
    await tool('add_scene', { src: 'scenes/title.tsx', track: 'v2-e2e', startSec: 1, durationSec: 2, props: { title: 'E2E', subtitle: 'agent flow' } })
    await tool('add_caption', { text: 'hello from the agent', startSec: 0.5, durationSec: 2 })
    await tool('end_run')

    const tl = await timeline()
    expect(tl.tracks.find((t: any) => t.id === v1).items).toHaveLength(2)
    expect(tl.tracks.find((t: any) => t.id === 'v2-e2e').items).toHaveLength(1)
    expect(tl.tracks.find((t: any) => t.kind === 'caption').items).toHaveLength(1)

    // a human comments and sends it to the connected agent
    await until('agent registered', async () => ((await http('GET', '/api/agents')).json.agents as any[]).some((a) => a.client === 'claude-e2e'))
    const c = await http('POST', '/api/comments', { sequence: seqId, comment: { at: 45, text: 'make the title bigger' } })
    expect(c.status).toBe(200)
    expect((await http('POST', '/api/send-to-agent', { sequence: seqId, mode: 'connected' })).json).toEqual({ via: 'connected', agent: 'claude-e2e' })
    await until('logging notification', async () => logs.includes('1 new edit requests in Open VFX Studio — call get_pending_edits.'))
    const pending = await tool('get_pending_edits')
    expect(JSON.parse(pending.content.find((x) => x.type === 'text')!.text!)[0]).toMatchObject({ id: c.json.comment.id, text: 'make the title bigger' })
    expect(pending.content.some((x) => x.type === 'image')).toBe(true)

    // a frame inside the scene is non-trivial: bigger than the empty (past-the-end) frame at the same width
    const png = async (atSec: number) => {
      const r = await tool('get_frame', { atSec })
      const img = r.content.find((x) => x.type === 'image')!
      return Buffer.from(img.data!, 'base64')
    }
    const inScene = await png(1.5)
    const empty = await png(30)
    expect(inScene.subarray(0, 8).toString('hex')).toBe('89504e470d0a1a0a')
    expect(inScene.length).toBeGreaterThan(empty.length)

    // render, then check the duration
    const outFile = path.join(work, 'out.mp4')
    const job = (await tool('render', { preset: 'preview', outFile })).json()
    await jobDone(job.id)
    expect(existsSync(outFile)).toBe(true)
    expect(Math.abs(probeDuration(outFile) - 5)).toBeLessThanOrEqual(0.1)

    // undo the agent's run: no items remain
    await tool('undo_run', { runId: run.id })
    const after = await timeline()
    expect(after.tracks.flatMap((t: any) => t.items)).toHaveLength(0)
  }, 300_000)
})
