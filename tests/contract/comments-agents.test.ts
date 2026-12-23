import { existsSync, readFileSync, realpathSync, writeFileSync } from 'node:fs'
import path from 'node:path'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import { agent, cleanupTmp, createProject, hasFfmpeg, human, skipUnless, startBinaryCore, tmpDir, until, type BinaryCore } from './harness.js'

let core: BinaryCore
let seqId: string
let dir: string

beforeAll(async () => {
  core = await startBinaryCore()
  ;({ seqId, dir } = await createProject(core, { width: 640, height: 360 }))
})
afterAll(async () => {
  await core.stop()
  cleanupTmp()
})

const addComment = async (text: string, extra: Record<string, unknown> = {}) => {
  const r = await core.api('POST', '/api/comments', { sequence: seqId, comment: { at: 3, text, ...extra }, actor: human })
  expect(r.status, r.text).toBe(200)
  return r.json.comment
}
const comments = async (q = '') => (await core.api('GET', `/api/comments${q}`)).json.comments as any[]

/** A minimal ACP agent (JSON-RPC lines on stdio): logs every message with its cwd to argv[2], answers one turn. */
const FAKE_ACP_AGENT = `import { appendFileSync } from 'node:fs'
import readline from 'node:readline'
const log = process.argv[2]
const send = (m) => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', ...m }) + '\\n')
readline.createInterface({ input: process.stdin }).on('line', (line) => {
  const m = JSON.parse(line)
  appendFileSync(log, JSON.stringify({ m, cwd: process.cwd() }) + '\\n')
  if (m.method === 'initialize') send({ id: m.id, result: { protocolVersion: 1, agentCapabilities: {}, authMethods: [] } })
  else if (m.method === 'session/new') send({ id: m.id, result: { sessionId: 's1' } })
  else if (m.method === 'session/prompt') {
    send({ method: 'session/update', params: { sessionId: 's1', update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: 'on it' } } } })
    send({ id: m.id, result: { stopReason: 'end_turn' } })
  } else if (m.id !== undefined && m.method) send({ id: m.id, error: { code: -32601, message: 'Method not found' } })
})
`

describe('comments', () => {
  it('adds a comment with defaults, lists and filters it, and broadcasts a comments event', async () => {
    const ws = await core.events()
    try {
      const c = await addComment('make the title bigger', { region: { x: 0.1, y: 0.2, w: 0.3, h: 0.4 }, itemIds: ['i1'] })
      expect(c).toMatchObject({ id: expect.any(String), at: 3, text: 'make the title bigger', author: 'josh', status: 'pending', resolution: null, screenshot: null, drawing: null, itemIds: ['i1'], region: { x: 0.1, y: 0.2, w: 0.3, h: 0.4 } })
      expect(Date.parse(c.createdAt)).not.toBeNaN()
      await ws.waitFor((m) => m.type === 'comments' && m.sequence === seqId)
      expect((await comments()).find((x) => x.id === c.id)).toMatchObject({ sequence: seqId, status: 'pending' })
      expect((await comments('?status=resolved')).find((x) => x.id === c.id)).toBeUndefined()
      expect((await comments(`?sequence=${seqId}&status=pending`)).find((x) => x.id === c.id)).toBeDefined()
      expect((await core.api('GET', '/api/comments?status=bogus')).status).toBe(400)
      expect((await core.api('POST', '/api/comments', { sequence: 'nope', comment: { at: 0, text: 'x' } })).status).toBe(404)
      expect((await core.api('POST', '/api/comments', { sequence: seqId, comment: { at: -1 } })).status).toBe(400)
    } finally {
      ws.close()
    }
  })

  it.skipIf(skipUnless(hasFfmpeg))('captures the frame the user saw as the comment screenshot (PNG), served by comment id', async () => {
    const r = await core.api('POST', '/api/comments', { sequence: seqId, captureFrame: true, comment: { at: 0, text: 'with a frame' }, actor: human })
    expect(r.status, r.text).toBe(200)
    const c = r.json.comment
    expect(c.screenshot).toBe(`cache/comments/${c.id}.png`)
    expect(existsSync(path.join(dir, 'cache', 'comments', `${c.id}.png`))).toBe(true)
    const shot = await core.api('GET', `/api/comments/${c.id}/screenshot`)
    expect(shot.status).toBe(200)
    expect(shot.headers['content-type']).toBe('image/png')
    expect(shot.body.subarray(1, 4).toString()).toBe('PNG')
    expect(shot.body.readUInt32BE(16)).toBe(640)
    const plain = await addComment('no frame')
    expect((await core.api('GET', `/api/comments/${plain.id}/screenshot`)).status).toBe(404)
    expect((await core.api('GET', '/api/comments/nope/screenshot')).status).toBe(404)
  })

  it('resolves a comment with a note; 404 for unknown', async () => {
    const c = await addComment('fix the cut')
    const r = await core.api('POST', `/api/comments/${c.id}/resolve`, { resolution: 'trimmed 2s', actor: agent })
    expect(r.status).toBe(200)
    expect(r.json.comment).toMatchObject({ id: c.id, status: 'resolved', resolution: 'trimmed 2s' })
    expect((await comments('?status=resolved')).map((x) => x.id)).toContain(c.id)
    expect((await core.api('POST', '/api/comments/nope/resolve', { resolution: 'x' })).status).toBe(404)
  })
})

describe('send to agent', () => {
  it('answers 409 NothingPending when nothing is pending', async () => {
    for (const c of await comments('?status=pending')) await core.api('POST', `/api/comments/${c.id}/resolve`, { resolution: 'x' })
    const r = await core.api('POST', '/api/send-to-agent', { sequence: seqId })
    expect([r.status, r.json.error.code]).toEqual([409, 'NothingPending'])
    expect((await core.api('POST', '/api/send-to-agent', { sequence: 'nope' })).status).toBe(404)
  })

  it('with the external agent setting, tells a connected agent (WS hello role:agent): via connected, comments sent, pending_edits event', async () => {
    writeFileSync(path.join(core.home, 'settings.json'), JSON.stringify({ agent: 'external' }))
    const c1 = await addComment('one')
    const c2 = await addComment('two')
    const ui = await core.events({ hello: { role: 'ui', client: 'studio' } })
    const mcp = await core.events({ hello: { role: 'agent', client: 'claude-code' } })
    try {
      const listed = await until('the agent to register', async () => {
        const a = (await core.api('GET', '/api/agents')).json.agents
        return a.length ? a : false
      })
      expect(listed).toHaveLength(1) // the ui client is not an agent
      expect(listed[0]).toMatchObject({ client: 'claude-code', id: expect.any(String), connectedAt: expect.any(String) })
      await ui.waitFor((m) => m.type === 'agents' && m.agents.length === 1)

      const r = await core.api('POST', '/api/send-to-agent', { sequence: seqId })
      expect(r.status).toBe(200)
      expect(r.json).toEqual({ via: 'connected', agent: 'claude-code' })
      const ev = await mcp.waitFor((m) => m.type === 'pending_edits')
      expect(ev.count).toBe(2)
      const byId = new Map((await comments()).map((c) => [c.id, c]))
      expect([byId.get(c1.id).status, byId.get(c2.id).status]).toEqual(['sent', 'sent'])
      // Sent comments are not pending any more.
      expect((await core.api('POST', '/api/send-to-agent', { sequence: seqId })).json.error.code).toBe('NothingPending')
      // Nothing is pending any more, so even an explicit mode is refused.
      const forced = await core.api('POST', '/api/send-to-agent', { sequence: seqId, mode: 'connected' })
      expect(forced.json.error.code).toBe('NothingPending')
    } finally {
      mcp.close()
      ui.close()
    }
    await until('the agent to unregister', async () => (await core.api('GET', '/api/agents')).json.agents.length === 0)
  })

  it('answers 409 NoAgent for mode=connected with no agent connected, leaving the comments pending', async () => {
    const c = await addComment('still pending')
    const r = await core.api('POST', '/api/send-to-agent', { sequence: seqId, mode: 'connected' })
    expect([r.status, r.json.error.code]).toEqual([409, 'NoAgent'])
    expect((await comments()).find((x) => x.id === c.id).status).toBe('pending')
  })

  it('prompts the in-app agent (a custom ACP command) in the project folder with the OVS MCP server attached', async () => {
    const work = await tmpDir('ovs-agent ') // a path with a space
    const log = path.join(work, 'acp.jsonl')
    writeFileSync(path.join(work, 'agent.mjs'), FAKE_ACP_AGENT)
    // Settings live in OVS_HOME/settings.json: a custom ACP agent command.
    writeFileSync(path.join(core.home, 'settings.json'), JSON.stringify({ agent: 'custom', customCommand: `"${process.execPath}" "${path.join(work, 'agent.mjs')}" "${log}"` }))
    const pending = await comments('?status=pending')
    expect(pending.length).toBeGreaterThan(0)
    const ui = await core.events({ hello: { role: 'ui', client: 'studio' } })
    try {
      const r = await core.api('POST', '/api/send-to-agent', { sequence: seqId })
      expect(r.status, r.text).toBe(200)
      expect(r.json).toMatchObject({ via: 'chat', agent: expect.stringMatching(/^node/i) })
      await ui.waitFor((m) => m.type === 'chat' && m.entry?.text === 'on it')
      const chat = await until('the turn to end', async () => {
        const c = (await core.api('GET', '/api/chat')).json
        return c.status.state === 'ready' ? c : false
      })
      expect(chat.entries.map((e: any) => e.role)).toEqual(['user', 'agent'])
      const seen = readFileSync(log, 'utf8').trim().split('\n').map((l) => JSON.parse(l))
      const newSession = seen.find((s) => s.m.method === 'session/new')
      expect(path.resolve(newSession.m.params.cwd).toLowerCase()).toBe(path.resolve(dir).toLowerCase())
      // A process says its folder without links (a Mac's temporary folder is behind one).
      expect(realpathSync(newSession.cwd).toLowerCase()).toBe(realpathSync(dir).toLowerCase())
      expect(newSession.m.params.mcpServers[0]).toMatchObject({ name: 'ovs', args: ['mcp'] })
      const prompt = seen.find((s) => s.m.method === 'session/prompt').m.params.prompt[0].text
      expect(prompt).toContain('get_pending_edits')
      expect(prompt).toContain('begin_run')
      expect((await comments()).filter((c) => c.status === 'pending')).toEqual([])
      expect((await core.api('GET', '/api/agents')).json.agents).toEqual([])
    } finally {
      ui.close()
    }
  })

  it('hands the comments back to pending when the in-app agent fails to run', async () => {
    await core.api('POST', '/api/chat/stop', {})
    const c = await addComment('retry me')
    const work = await tmpDir('ovs-agent-')
    const script = path.join(work, 'fail.mjs')
    writeFileSync(script, `console.error('boom: no credentials')\nprocess.exit(3)\n`)
    writeFileSync(path.join(core.home, 'settings.json'), JSON.stringify({ agent: 'custom', customCommand: `"${process.execPath}" "${script}"` }))
    const r = await core.api('POST', '/api/send-to-agent', { sequence: seqId })
    expect(r.json.via).toBe('chat')
    const chat = await until('the chat error', async () => {
      const s = (await core.api('GET', '/api/chat')).json.status
      return s.state === 'error' ? s : false
    })
    expect(chat.error).toContain('boom')
    await until('the comment to return to pending', async () => (await comments()).find((x) => x.id === c.id)?.status === 'pending')
  })

  it('answers 400 Invalid when the agent is custom but no command is set, leaving comments pending', async () => {
    const c = await addComment('no command')
    writeFileSync(path.join(core.home, 'settings.json'), JSON.stringify({ agent: 'custom', customCommand: null }))
    const r = await core.api('POST', '/api/send-to-agent', { sequence: seqId })
    expect([r.status, r.json.error.code]).toEqual([400, 'Invalid'])
    expect((await comments()).find((x) => x.id === c.id).status).toBe('pending')
  })
})
