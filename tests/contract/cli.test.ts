import { chmodSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import path from 'node:path'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import { cleanupTmp, clipOp, fakeAsset, hasFfmpeg, hasFfprobe, hasH264Encoder, makeMedia, probeDuration, runCli, skipUnless, startBinaryCore, tmpDir, type BinaryCore } from './harness.js'

let core: BinaryCore
let proj: string
let seqId: string
let v1: string

const cli = (args: string[], o: Parameters<typeof runCli>[2] = {}) => runCli(args, core.home, o)
const ok = async (args: string[], o?: Parameters<typeof runCli>[2]) => {
  const r = await cli(args, o)
  expect(r.code, `ovs ${args.join(' ')}\n${r.err}`).toBe(0)
  return r
}

beforeAll(async () => {
  core = await startBinaryCore()
  proj = path.join(await tmpDir('ovs-cli-'), '내 영상 프로젝트')
})
afterAll(async () => {
  await core.stop()
  cleanupTmp()
})

describe('ovs cli: project and timeline', () => {
  it('new creates a project (attaching to the running core); timeline shows 3 tracks', async () => {
    const r = await ok(['new', proj, '--name', 'Demo', '--fps', '24', '--size', '1280x720'])
    expect(r.out).toBe(`created Demo at ${proj}\n`)
    const p = JSON.parse(readFileSync(path.join(proj, 'project.json'), 'utf8'))
    expect([p.name, p.fps, p.width, p.height]).toEqual(['Demo', 24, 1280, 720])
    const project = (await core.api('GET', '/api/project')).json.project
    seqId = project.mainSequence
    const t = await ok(['timeline', '--json'])
    const seq = JSON.parse(t.out)
    expect(seq.id).toBe(seqId)
    expect(seq.tracks).toHaveLength(3)
    v1 = seq.tracks.find((x: any) => x.kind === 'video').id
    const text = await ok(['timeline'])
    expect(text.out).toMatch(/^Main \(\w+\)\n/m)
    expect(text.out).toMatch(/^V1 \[video\] /m)
    expect(text.out).toMatch(/^A1 \[audio\] /m)
    expect((await ok(['timeline', '--sequence', seqId])).out).toBe(text.out)
  })

  it('new rejects a bad --size or --fps with exit code 1 and no project', async () => {
    const bad = await cli(['new', path.join(await tmpDir(), 'x'), '--size', 'big'])
    expect(bad.code).toBe(1)
    expect(bad.err).toContain('invalid --size')
    expect((await cli(['new', path.join(await tmpDir(), 'y'), '--fps', '0'])).code).toBe(1)
    const exists = await cli(['new', proj])
    expect(exists.code).toBe(1)
    expect(exists.err).toMatch(/^Exists: /)
  })

  it('exits 1 telling the user how to start a core when none is running', async () => {
    const empty = await tmpDir('ovs-empty-home-')
    const r = await runCli(['timeline'], empty)
    expect(r.code).toBe(1)
    expect(r.err).toContain('no OVS core is running')
  })

  it('an unknown command or missing argument exits 1', async () => {
    expect((await cli(['frobnicate'])).code).toBe(1)
    expect((await cli(['import'])).code).toBe(1)
  })
})

describe('ovs cli: ops, undo', () => {
  it('ops applies a file, `-` reads stdin, --agent sets the actor, and the run and description are recorded', async () => {
    await core.api('POST', '/api/ops', { actor: { kind: 'human', name: 'josh' }, ops: [{ op: 'addAsset', asset: fakeAsset('av') }] })
    const dir = await tmpDir()
    const file = path.join(dir, 'ops.json')
    writeFileSync(file, JSON.stringify([clipOp(seqId, v1, 'k1', 0)]))
    const a = await ok(['ops', file])
    expect(JSON.parse(a.out)).toMatchObject({ touched: { k1: 1 }, rev: expect.any(Number), entryId: expect.any(String) })

    const b = await ok(['ops', '-', '--agent', 'claude', '--description', 'add k2'], { stdin: JSON.stringify({ ops: [clipOp(seqId, v1, 'k2', 100)] }) })
    expect(JSON.parse(b.out).touched).toEqual({ k2: 1 })
    const hist = (await core.api('GET', '/api/history')).json.entries
    expect(hist.at(-1)).toMatchObject({ description: 'add k2', actor: { kind: 'agent', name: 'claude' } })
    expect(hist.at(-2).actor).toEqual({ kind: 'human', name: 'cli' })

    const run = (await core.api('POST', '/api/runs', { actor: { kind: 'agent', name: 'claude' }, description: 'cli run' })).json
    const c = await ok(['ops', '-', '--agent', 'claude', '--run', run.id], { stdin: JSON.stringify([clipOp(seqId, v1, 'k3', 200)]) })
    expect(JSON.parse(c.out).touched).toEqual({ k3: 1 })
    expect((await core.api('GET', '/api/history')).json.entries.at(-1).runId).toBe(run.id)
    // People edit once the agent is done (spec: agent chains).
    await core.api('POST', `/api/runs/${run.id}/end`, {})
  })

  it('ops exits 2 and prints the code on a stale or invalid op; 1 on unreadable input', async () => {
    const stale = await cli(['ops', '-'], { stdin: JSON.stringify([{ op: 'moveItem', sequence: seqId, item: 'k1', start: 9, expect: 99 }]) })
    expect(stale.code).toBe(2)
    expect(stale.err).toMatch(/^StaleVersion: .* \(item k1\)\n$/)
    const missing = await cli(['ops', '-'], { stdin: JSON.stringify([{ op: 'moveItem', sequence: seqId, item: 'ghost', start: 9 }]) })
    expect(missing.code).toBe(2)
    expect(missing.err).toMatch(/^NotFound: /)
    const junk = await cli(['ops', '-'], { stdin: 'not json' })
    expect(junk.code).toBe(1)
    expect(junk.err).toContain('ops are not valid JSON')
    const notArray = await cli(['ops', '-'], { stdin: '{"nope":1}' })
    expect(notArray.code).toBe(1)
    expect(notArray.err).toContain('ops must be a JSON array')
    expect((await cli(['ops', path.join(core.home, 'missing.json')])).code).toBe(1)
    const internal = await cli(['ops', '-'], { stdin: JSON.stringify([{ op: 'removeAsset', asset: 'av' }]) })
    expect(internal.code).toBe(2) // Invalid is an op error
    expect(internal.err).toMatch(/^Invalid: /)
  })

  it('timeline lists the items just added with their versions', async () => {
    const t = await ok(['timeline'])
    expect(t.out).toMatch(/^ {2}k1 clip @0 \+30 v1 "av"$/m)
    expect(t.out).toMatch(/^ {2}k2 clip @100 \+30 v1 "av"$/m)
  })

  it('undo --entry and --run revert edits and print the result; bad usage exits 1, unknown ids exit 2', async () => {
    const hist = (await core.api('GET', '/api/history')).json
    const k3 = hist.entries.find((e: any) => e.ops.some((o: any) => o.item?.id === 'k3'))
    const entry = await ok(['undo', '--entry', k3.id])
    expect(JSON.parse(entry.out)).toEqual({ undone: 1, conflicts: [] })
    const runId = hist.runs.at(-1).id
    // Nothing of that run is left to undo: the run id is accepted but there is nothing to revert.
    expect(JSON.parse((await ok(['undo', '--run', runId])).out).conflicts).toEqual([])
    expect((await cli(['undo'])).code).toBe(1)
    expect((await cli(['undo', '--run', 'a', '--entry', 'b'])).code).toBe(1)
    const none = await cli(['undo', '--entry', 'hnope'])
    expect(none.code).toBe(2)
    expect(none.err).toMatch(/^NotFound: /)
    const forced = await ok(['undo', '--entry', hist.entries.find((e: any) => e.ops.some((o: any) => o.item?.id === 'k2')).id, '--force', '--agent', 'claude'])
    expect(JSON.parse(forced.out).undone).toBe(1)
    expect((await core.api('GET', '/api/history')).json.entries.at(-1).actor).toEqual({ kind: 'agent', name: 'claude' })
  })
})

describe.skipIf(skipUnless(hasFfmpeg))('ovs cli: media, render, export, jobs', () => {
  let mp4: string
  beforeAll(async () => {
    mp4 = makeMedia(path.join(await tmpDir(), '내 영상 프로젝트')).mp4
  })

  it('import prints `<id> <kind> <path>` per file and exits 2 (Invalid) for a missing file', async () => {
    const r = await ok(['import', mp4])
    const m = /^(\w+) video (.+)$/m.exec(r.out)
    expect(m, r.out).not.toBeNull()
    expect(m![2]).toBe(mp4)
    expect(Object.keys((await core.api('GET', '/api/project')).json.project.assets)).toContain(m![1])
    const missing = await cli(['import', path.join(core.home, 'missing.mp4')])
    expect(missing.code).toBe(2)
    expect(missing.err).toMatch(/^Invalid: /)
    // Replace the placeholder-asset clips from the ops tests with the real 2 s clip, for the render below.
    const seq = (await core.api('GET', `/api/sequence/${seqId}`)).json
    const fake = seq.tracks.flatMap((t: any) => t.items).filter((i: any) => i.asset === 'av')
    const del = await core.api('POST', '/api/ops', { actor: { kind: 'human', name: 'cli' }, ops: fake.map((i: any) => ({ op: 'deleteItem', sequence: seqId, item: i.id })) })
    expect(del.status, del.text).toBe(200)
    const asset = (await core.api('GET', '/api/project')).json.project.assets[m![1]!]
    const addR = await core.api('POST', '/api/ops', { actor: { kind: 'human', name: 'cli' }, ops: [{ op: 'addItem', sequence: seqId, track: v1, item: { id: 'r1', type: 'clip', start: 0, asset: asset.id, in: 0, out: asset.durationFrames, volumeDb: 0, transform: { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 } } }] })
    expect(addR.status, addR.text).toBe(200)
  })

  it('jobs lists jobs one per line and --json machine-readably', async () => {
    const lines = (await ok(['jobs'])).out.trim().split('\n')
    expect(lines.length).toBeGreaterThan(0)
    for (const l of lines) expect(l).toMatch(/^\S+ (proxy|thumbs|waveform|render|export-otio|agent) (queued|running|done|failed|cancelled) \d+% .+/)
    const json = JSON.parse((await ok(['jobs', '--json'])).out)
    expect(json.length).toBe(lines.length)
    expect(json[0]).toMatchObject({ id: expect.any(String), kind: expect.any(String), state: expect.any(String) })
  })

  describe.skipIf(skipUnless(hasH264Encoder, hasFfprobe))('with an H.264 encoder', () => {
    it('render waits, prints job/progress/done lines and writes the file', async () => {
      const r = await ok(['render', '--preset', 'youtube', '-o', 'out/cli.mp4'])
      const lines = r.out.trim().split('\n')
      expect(lines[0]).toMatch(/^job \S+ Render .*cli\.mp4/)
      expect(lines.some((l) => /^render \d+% (running|done)$/.test(l))).toBe(true)
      const out = path.join(proj, 'out', 'cli.mp4')
      // `done <job result>`: the render job result is {outFile, chunks, resumed}.
      expect(lines.at(-1)).toMatch(/^done \{/)
      expect(JSON.parse(lines.at(-1)!.slice(5))).toMatchObject({ outFile: out, chunks: expect.any(Number) })
      expect(existsSync(out)).toBe(true)
      expect(Math.abs(probeDuration(out) - 2)).toBeLessThan(0.2)
    }, 240_000)

    it('render exits 2 (Invalid) and names the problem for an unknown preset', async () => {
      const r = await cli(['render', '--preset', 'nope'])
      expect(r.code).toBe(2)
      expect(r.err).toMatch(/^Invalid: .*unknown preset nope/)
    })
  })

  // OTIO export is JSON only: no encoder needed.
  it('export-otio writes the file and prints `job` and `done <path>`', async () => {
    const out = path.join(await tmpDir(), '내 출력', 'cut.otio')
    const r = await ok(['export-otio', out])
    const lines = r.out.trim().split('\n')
    expect(lines[0]).toMatch(/^job \S+ Export /)
    expect(lines.at(-1)).toBe(`done ${out}`)
    expect(JSON.parse(readFileSync(out, 'utf8')).OTIO_SCHEMA).toMatch(/^Timeline\.1/)
  }, 120_000)
})

describe('ovs connect', () => {
  async function fakeClaude(exitCode = 0) {
    const bin = await tmpDir('ovs-shim-')
    const log = path.join(bin, 'argv.json')
    // The shim finds argv.json next to itself (%~dp0 / $0) rather than embedding the path: cmd.exe reads a .cmd file in
    // the OEM code page, so a non-ASCII temp path (CONTRACT_TMP_ROOT under `내 영상 프로젝트`) written into it is garbled.
    const body = (logArg: string) => `node -e "require('fs').writeFileSync(process.argv[1], JSON.stringify(process.argv.slice(2)))" ${logArg}`
    if (process.platform === 'win32') writeFileSync(path.join(bin, 'claude.cmd'), `@echo off\r\n${body('"%~dp0argv.json"')} %*\r\nexit /b ${exitCode}\r\n`)
    else {
      writeFileSync(path.join(bin, 'claude'), `#!/bin/sh\n${body('"$(dirname "$0")/argv.json"')} "$@"\nexit ${exitCode}\n`)
      chmodSync(path.join(bin, 'claude'), 0o755)
    }
    const home = await tmpDir('ovs-userhome-')
    mkdirSync(home, { recursive: true })
    // One PATH key only: the harness's childEnv replaces the inherited `Path` on Windows (names are case-insensitive).
    const env = { PATH: bin + path.delimiter + (process.env.PATH ?? process.env.Path ?? ''), USERPROFILE: home, HOME: home }
    return { log, home, env }
  }

  it('claude --yes runs `claude mcp add --scope user [--env=K=V] ovs -- <launch> mcp` and installs the skill', async () => {
    const f = await fakeClaude()
    const r = await ok(['connect', 'claude', '--yes'], { env: f.env })
    const argv: string[] = JSON.parse(readFileSync(f.log, 'utf8'))
    expect(argv.slice(0, 4)).toEqual(['mcp', 'add', '--scope', 'user'])
    const sep = argv.indexOf('--')
    expect(sep).toBeGreaterThan(4)
    expect(argv.slice(4, sep - 1).every((a) => /^--env=[A-Z_]+=/.test(a))).toBe(true)
    expect(argv[sep - 1]).toBe('ovs')
    expect(argv.at(-1)).toBe('mcp') // the launch command ends with the `mcp` subcommand
    expect(argv.length).toBeGreaterThan(sep + 1)
    const skill = path.join(f.home, '.claude', 'skills', 'ovs-editor', 'SKILL.md')
    expect(readFileSync(skill, 'utf8')).toMatch(/^---\r?\nname: ovs-editor/)
    expect(r.out).toContain('This will:')
    expect(r.out).toContain('claude mcp add --scope user')
    expect(r.out).toContain(`Registered the ovs MCP server with Claude Code and installed ${skill}`)
  })

  it('without --yes, answering n on stdin changes nothing', async () => {
    const f = await fakeClaude()
    const r = await ok(['connect', 'claude'], { env: f.env, stdin: 'n\n' })
    expect(r.out).toContain('Cancelled; nothing changed.')
    expect(existsSync(f.log)).toBe(false)
    expect(existsSync(path.join(f.home, '.claude'))).toBe(false)
  })

  it('when `claude mcp add` fails it registers in ~/.claude.json and installs the skill (like the desktop app); unknown agents exit 1', async () => {
    const f = await fakeClaude(1)
    const r = await cli(['connect', 'claude', '--yes'], { env: f.env })
    expect(r.code).toBe(0)
    expect(JSON.parse(readFileSync(path.join(f.home, '.claude.json'), 'utf8')).mcpServers.ovs.command).toBeTruthy()
    expect(existsSync(path.join(f.home, '.claude', 'skills', 'ovs-editor', 'SKILL.md'))).toBe(true)
    const unknown = await cli(['connect', 'vim', '--yes'], { env: f.env })
    expect(unknown.code).toBe(1)
    expect(unknown.err).toContain('unknown agent "vim"')
  })

  it('codex --yes adds the [mcp_servers.ovs] block to ~/.codex/config.toml, keeping the rest', async () => {
    const f = await fakeClaude()
    mkdirSync(path.join(f.home, '.codex'), { recursive: true })
    writeFileSync(path.join(f.home, '.codex', 'config.toml'), 'model = "x"\n')
    await ok(['connect', 'codex', '--yes'], { env: f.env })
    const toml = readFileSync(path.join(f.home, '.codex', 'config.toml'), 'utf8')
    expect(toml.startsWith('model = "x"\n')).toBe(true)
    expect(toml).toMatch(/\[mcp_servers\.ovs\]\ncommand = ".+"\nargs = \[.*"mcp"\]/)
    expect(existsSync(path.join(f.home, '.codex', 'ovs-AGENTS.md'))).toBe(true)
  })
})
