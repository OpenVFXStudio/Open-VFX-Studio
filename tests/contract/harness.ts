// Black-box harness: every test talks to a core binary over HTTP / WS / MCP-stdio / CLI only (no imports from @ovs/*).
// `OVS_BIN` picks the binary under test: unset = the Rust release build `target/release/ovs[.exe]`, which
// has to be built before the run (`global-setup.ts` checks it). The TypeScript core is gone, so there is no shim to detect or skip for.
import { spawn, spawnSync, type ChildProcess } from 'node:child_process'
import { existsSync, mkdirSync, readFileSync, rmSync, statSync } from 'node:fs'
import { mkdtemp, readFile } from 'node:fs/promises'
import http from 'node:http'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { Client } from '@modelcontextprotocol/sdk/client/index.js'
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js'
import WebSocket from 'ws'

const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..')
export const FIXTURES = path.join(REPO, 'tests', 'fixtures')
/** The release build of the Rust core: the default binary under test. */
export const DEFAULT_OVS_BIN = path.join(REPO, 'target', 'release', process.platform === 'win32' ? 'ovs.exe' : 'ovs')
export const OVS_BIN = process.env.OVS_BIN || DEFAULT_OVS_BIN
// Every suite (and the `rust-only` blocks) needs a real executable: a missing file or a script fails at load,
// never a silent skip.
if (!existsSync(OVS_BIN) || !statSync(OVS_BIN).isFile()) throw new Error(`OVS_BIN ${OVS_BIN} is not a file (run \`cargo build --release -p ovs\`)`)
if (/\.(mjs|cjs|js|ts)$/i.test(OVS_BIN)) throw new Error(`OVS_BIN ${OVS_BIN} is a script; the contract suite runs the Rust \`ovs\` binary`)
/**
 * Strict mode for the parity gate (`scripts/parity.mjs` sets it): `CONTRACT_REQUIRE_MEDIA=1` turns every
 * media / Chrome / encoder skip into a failure — the harness throws at load, naming what is missing, so no test file
 * can silently skip its media cases.
 */
export const REQUIRE_MEDIA = process.env.CONTRACT_REQUIRE_MEDIA === '1'
/**
 * Every temp folder (OVS homes, projects, media) is created under `CONTRACT_TMP_ROOT` when set (created if missing),
 * else the OS temp dir. The parity gate runs the suite a second time with a root named `내 영상 프로젝트`
 * (Review Focus 2: spaces and Korean characters in every path the core touches).
 */
const TMP_ROOT = process.env.CONTRACT_TMP_ROOT || tmpdir()
mkdirSync(TMP_ROOT, { recursive: true })

/** Command + args that run `ovs <args>` for the binary under test. */
export function ovsCommand(args: string[]): { command: string; args: string[] } {
  return { command: OVS_BIN, args }
}

export function ffmpegBin(): string {
  return process.env.OVS_FFMPEG || 'ffmpeg'
}
export function ffprobeBin(): string {
  return process.env.OVS_FFPROBE || 'ffprobe'
}
export const hasFfmpeg = spawnSync(ffmpegBin(), ['-version'], { windowsHide: true }).status === 0
export const hasFfprobe = spawnSync(ffprobeBin(), ['-version'], { windowsHide: true }).status === 0
const systemChrome =
  process.platform === 'win32' ? 'C:/Program Files/Google/Chrome/Application/chrome.exe' : process.platform === 'darwin' ? '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome' : '/usr/bin/google-chrome'
/** The dev cache `pnpm fetch:chrome` fills; the core finds it after OVS_CHROME. */
const cachedShell = (() => {
  const plat = process.platform === 'win32' ? 'win64' : process.platform === 'darwin' ? (process.arch === 'arm64' ? 'mac-arm64' : 'mac-x64') : 'linux64'
  return path.join(REPO, '.cache', 'chrome-headless-shell', plat, `chrome-headless-shell${process.platform === 'win32' ? '.exe' : ''}`)
})()
/** The Chrome the core under test will use (same lookup order as the core: OVS_CHROME, dev-cache shell, system). */
export const chromePath = (): string => process.env.OVS_CHROME || (existsSync(cachedShell) ? cachedShell : systemChrome)
export const hasChrome = existsSync(chromePath())

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms))

export async function until<T>(what: string, fn: () => Promise<T | undefined | false | null> | T | undefined | false | null, timeoutMs = 60_000): Promise<T> {
  const deadline = Date.now() + timeoutMs
  for (;;) {
    const v = await fn()
    if (v) return v
    if (Date.now() > deadline) throw new Error(`timed out waiting for ${what}`)
    await sleep(100)
  }
}

const tmpRoots: string[] = []
export async function tmpDir(prefix = 'ovs-contract-'): Promise<string> {
  const d = await mkdtemp(path.join(TMP_ROOT, prefix))
  tmpRoots.push(d)
  return d
}
export function cleanupTmp(): void {
  for (const d of tmpRoots.splice(0)) rmSync(d, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 })
}

export type Res = { status: number; headers: Record<string, string | string[] | undefined>; body: Buffer; text: string; json: any }

/** One raw HTTP request to 127.0.0.1:<port>. The path is sent byte for byte (no normalisation), Host defaults to 127.0.0.1:<port>. */
export function rawRequest(port: number, o: { method?: string; path: string; headers?: Record<string, string>; body?: unknown }): Promise<Res> {
  return new Promise((resolve, reject) => {
    const payload = o.body === undefined ? undefined : Buffer.from(typeof o.body === 'string' ? o.body : JSON.stringify(o.body))
    const headers: Record<string, string> = { host: `127.0.0.1:${port}`, ...o.headers }
    if (payload && !headers['content-type']) headers['content-type'] = 'application/json'
    if (payload) headers['content-length'] = String(payload.length)
    const req = http.request({ host: '127.0.0.1', port, method: o.method ?? 'GET', path: o.path, headers, setHost: false }, (res) => {
      const chunks: Buffer[] = []
      res.on('data', (c: Buffer) => chunks.push(c))
      res.on('end', () => {
        const body = Buffer.concat(chunks)
        const text = body.toString('utf8')
        let json: any
        try {
          json = JSON.parse(text)
        } catch {
          json = undefined
        }
        resolve({ status: res.statusCode ?? 0, headers: res.headers, body, text, json })
      })
    })
    req.on('error', reject)
    req.end(payload)
  })
}

export type Actor = { kind: 'human' | 'agent'; name: string }
export const human: Actor = { kind: 'human', name: 'josh' }
export const agent: Actor = { kind: 'agent', name: 'claude' }

export type BinaryCore = {
  port: number
  token: string
  mediaToken: string
  home: string
  stop(): Promise<void>
  /** Authenticated `/api` call (Bearer). */
  api(method: 'GET' | 'POST' | 'DELETE', url: string, body?: unknown, headers?: Record<string, string>): Promise<Res>
  /** `/media` call with the media token appended as `?mt=`. */
  media(url: string, headers?: Record<string, string>): Promise<Res>
  /** Raw request with the right Host and no credentials. */
  raw(o: { method?: string; path: string; headers?: Record<string, string>; body?: unknown }): Promise<Res>
  /** Opens `/api/events` and collects every event. */
  events(opts?: { hello?: { role: string; client: string }; token?: string | null; path?: string }): Promise<EventStream>
}

export type EventStream = { messages: any[]; ws: WebSocket; waitFor(pred: (m: any) => boolean, ms?: number): Promise<any>; close(): void }

/**
 * The child's environment: ours plus `OVS_HOME` plus `extra`. Windows env names are case-insensitive, so an `extra`
 * key replaces every inherited key that differs only in case (e.g. `PATH` replaces `Path`) — never two of them.
 */
export function childEnv(home: string, extra: Record<string, string | undefined> = {}): Record<string, string> {
  // No test reads the online model collection, nor the keychain, which is the computer's own.
  const over: Record<string, string | undefined> = { OVS_HOME: home, OVS_REGISTRY_URL: '', OVS_SECRETS: 'memory', ...extra }
  const same = (a: string, b: string) => (process.platform === 'win32' ? a.toUpperCase() === b.toUpperCase() : a === b)
  const base = Object.entries(process.env).filter(([k]) => !Object.keys(over).some((o) => same(o, k)))
  return Object.fromEntries([...base, ...Object.entries(over)].filter((e): e is [string, string] => e[1] !== undefined))
}

function killTree(p: ChildProcess): Promise<void> {
  return new Promise((resolve) => {
    if (p.exitCode !== null || p.signalCode !== null) return resolve()
    p.once('exit', () => resolve())
    if (process.platform === 'win32' && p.pid) spawnSync('taskkill', ['/pid', String(p.pid), '/t', '/f'], { windowsHide: true })
    else p.kill('SIGKILL')
    setTimeout(resolve, 5000).unref()
  })
}

/** Spawns `$OVS_BIN core --headless --port 0` with a fresh OVS_HOME and waits until `session.json` + `/api/health` answer. */
export async function startBinaryCore(opts: { projectDir?: string; env?: Record<string, string | undefined> } = {}): Promise<BinaryCore> {
  const home = await tmpDir('ovs-home-')
  const cmd = ovsCommand(['core', '--headless', '--port', '0', ...(opts.projectDir ? ['--project', opts.projectDir] : [])])
  const child = spawn(cmd.command, cmd.args, { env: childEnv(home, opts.env), stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true })
  let log = ''
  child.stdout?.on('data', (d) => (log += d))
  child.stderr?.on('data', (d) => (log += d))
  let exited = false
  child.on('exit', () => (exited = true))
  child.on('error', (e) => (log += `spawn error: ${e.message}\n`))

  const sessionFile = path.join(home, 'session.json')
  try {
    const s = await until(
      'the core session file and /api/health',
      async () => {
        if (exited) throw new Error(`core exited before it was ready:\n${log}`)
        if (!existsSync(sessionFile)) return false
        let sess: { port: number; token: string; pid: number }
        try {
          sess = JSON.parse(readFileSync(sessionFile, 'utf8'))
        } catch {
          return false
        }
        const r = await rawRequest(sess.port, { path: '/api/health', headers: { authorization: `Bearer ${sess.token}` } }).catch(() => null)
        return r && r.status === 200 ? sess : false
      },
      30_000,
    )
    const core: BinaryCore = {
      port: s.port,
      token: s.token,
      mediaToken: '',
      home,
      stop: async () => {
        await killTree(child)
      },
      api: (method, url, body, headers) => rawRequest(s.port, { method, path: url, headers: { authorization: `Bearer ${s.token}`, ...headers }, ...(body === undefined ? {} : { body }) }),
      media: (url, headers) => rawRequest(s.port, { path: `${url}${url.includes('?') ? '&' : '?'}mt=${core.mediaToken}`, headers }),
      raw: (o) => rawRequest(s.port, o),
      events: (o = {}) => openEvents(s.port, o.token === undefined ? s.token : o.token, o),
    }
    const session = await core.api('GET', '/api/session')
    core.mediaToken = session.json.mediaToken
    return core
  } catch (e) {
    await killTree(child)
    throw e
  }
}

async function openEvents(port: number, token: string | null, o: { hello?: { role: string; client: string }; path?: string }): Promise<EventStream> {
  const ws = new WebSocket(`ws://127.0.0.1:${port}${o.path ?? '/api/events'}${token === null ? '' : `?token=${token}`}`)
  const messages: any[] = []
  ws.on('message', (raw) => messages.push(JSON.parse(String(raw))))
  await new Promise<void>((resolve, reject) => {
    ws.once('open', () => resolve())
    ws.once('error', reject)
    ws.once('unexpected-response', (_req, res) => reject(new Error(`ws upgrade refused: ${res.statusCode}`)))
  })
  if (o.hello) ws.send(JSON.stringify({ type: 'hello', ...o.hello }))
  return {
    messages,
    ws,
    waitFor: (pred, ms = 15_000) => until('a WS event', () => messages.find(pred), ms),
    close: () => ws.close(),
  }
}

/** WS upgrade attempt: resolves with the HTTP status of a refusal, or 101 when it opened. */
export function wsStatus(port: number, pathAndQuery: string, headers?: Record<string, string>): Promise<number> {
  return new Promise((resolve) => {
    const ws = new WebSocket(`ws://127.0.0.1:${port}${pathAndQuery}`, { headers })
    ws.on('unexpected-response', (_req, res) => {
      resolve(res.statusCode ?? 0)
      ws.terminate()
    })
    ws.on('open', () => {
      resolve(101)
      ws.close()
    })
    ws.on('error', () => resolve(-1))
  })
}

/** Spawns `$OVS_BIN mcp` over stdio against the same OVS_HOME and returns a connected MCP client. */
export async function mcpClient(core: Pick<BinaryCore, 'home'>, o: { name?: string; env?: Record<string, string | undefined> } = {}): Promise<Client> {
  const cmd = ovsCommand(['mcp'])
  const transport = new StdioClientTransport({ command: cmd.command, args: cmd.args, env: childEnv(core.home, o.env), stderr: 'ignore' })
  const client = new Client({ name: o.name ?? 'contract-agent', version: '0.0.0' })
  await client.connect(transport)
  return client
}

export type CliResult = { code: number | null; out: string; err: string }

/** Runs `$OVS_BIN <args>`; resolves when it exits. */
export function runCli(args: string[], home: string, o: { stdin?: string; env?: Record<string, string | undefined>; timeoutMs?: number } = {}): Promise<CliResult> {
  const cmd = ovsCommand(args)
  return new Promise((resolve, reject) => {
    const p = spawn(cmd.command, cmd.args, { env: childEnv(home, o.env), stdio: ['pipe', 'pipe', 'pipe'], windowsHide: true })
    let out = ''
    let err = ''
    const timer = setTimeout(() => void killTree(p), o.timeoutMs ?? 120_000)
    p.stdout.on('data', (d) => (out += d))
    p.stderr.on('data', (d) => (err += d))
    p.on('error', reject)
    p.on('close', (code) => {
      clearTimeout(timer)
      resolve({ code, out, err })
    })
    p.stdin.end(o.stdin ?? '')
  })
}

/** Runs ffmpeg (OVS_FFMPEG or PATH); throws with stderr on failure. */
export function ffmpeg(args: string[]): void {
  const r = spawnSync(ffmpegBin(), ['-v', 'error', '-y', ...args], { windowsHide: true, encoding: 'utf8' })
  if (r.status !== 0) throw new Error(`ffmpeg failed: ${r.stderr}`)
}

/** Container duration in seconds via ffprobe (OVS_FFPROBE or PATH). */
/** The picture's width and height. */
export function probeSize(file: string): string {
  return spawnSync(ffprobeBin(), ['-v', 'error', '-select_streams', 'v:0', '-show_entries', 'stream=width,height', '-of', 'csv=p=0', file], { encoding: 'utf8', windowsHide: true }).stdout.trim()
}

export function probeDuration(file: string): number {
  const r = spawnSync(ffprobeBin(), ['-v', 'error', '-show_entries', 'format=duration', '-of', 'default=nw=1:nk=1', file], { windowsHide: true, encoding: 'utf8' })
  if (r.status !== 0) throw new Error(`ffprobe failed: ${r.stderr}`)
  return Number(r.stdout.trim())
}

/** Small synthetic media: a PNG, a WAV and a short mp4 with audio (testsrc + sine). */
export function makeMedia(dir: string): { png: string; wav: string; mp4: string } {
  mkdirSync(dir, { recursive: true })
  const png = path.join(dir, 'pic.png')
  const wav = path.join(dir, 'tone.wav')
  const mp4 = path.join(dir, 'clip.mp4')
  ffmpeg(['-f', 'lavfi', '-i', 'testsrc=size=320x180:rate=1', '-frames:v', '1', png])
  ffmpeg(['-f', 'lavfi', '-i', 'sine=frequency=440:duration=2', '-ar', '48000', wav])
  ffmpeg(['-f', 'lavfi', '-i', 'testsrc=size=320x180:rate=30:duration=2', '-f', 'lavfi', '-i', 'sine=frequency=330:duration=2', '-c:v', 'mpeg4', '-c:a', 'aac', '-shortest', mp4])
  return { png, wav, mp4 }
}

export async function readText(file: string): Promise<string> {
  return readFile(file, 'utf8')
}

/** Helpers over the HTTP API for the common "create a project and look at it" steps. */
export async function createProject(core: BinaryCore, o: { dir?: string; name?: string; fps?: number; width?: number; height?: number } = {}) {
  const dir = o.dir ?? path.join(await tmpDir('ovs-proj-'), '내 프로젝트')
  const r = await core.api('POST', '/api/project/create', { dir, name: o.name ?? 'Contract', ...(o.fps ? { fps: o.fps } : {}), ...(o.width ? { width: o.width } : {}), ...(o.height ? { height: o.height } : {}) })
  if (r.status !== 200) throw new Error(`create failed: ${r.status} ${r.text}`)
  const p = await core.api('GET', '/api/project')
  const seqId: string = p.json.project.mainSequence
  const seq = await core.api('GET', `/api/sequence/${seqId}`)
  const tracks: any[] = seq.json.tracks
  return { dir, seqId, v1: tracks.find((t) => t.kind === 'video').id as string, a1: tracks.find((t) => t.kind === 'audio')?.id as string | undefined, project: p.json.project }
}

export const TRANSFORM = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }

export const fakeAsset = (id: string, extra: Record<string, unknown> = {}) => ({
  id, path: `media/${id}.mp4`, kind: 'video', durationFrames: 100_000, srcFps: 30, width: 640, height: 360, hasAudio: false, vfr: false, proxy: null, meta: {}, ...extra,
})

export const clipOp = (seq: string, track: string, id: string, start: number, len = 30, asset = 'av') => ({
  op: 'addItem', sequence: seq, track, item: { id, type: 'clip', start, asset, in: 0, out: len, volumeDb: 0, transform: { ...TRANSFORM } },
})

/** Adds the placeholder asset `av` that clipOp uses. */
export async function addFakeAsset(core: BinaryCore, id = 'av'): Promise<void> {
  const r = await core.api('POST', '/api/ops', { actor: human, ops: [{ op: 'addAsset', asset: fakeAsset(id) }] })
  if (r.status !== 200) throw new Error(`addAsset failed: ${r.status} ${r.text}`)
}

export function itemsOf(seqJson: any): any[] {
  return seqJson.tracks.flatMap((t: any) => t.items)
}

/**
 * True when this ffmpeg has one of the H.264 encoders the core is allowed to use (never libx264).
 * The list is the core's own, `H264_CANDIDATES` in crates/ovs-media/src/encoders.rs: one written here again lacked the Mac's,
 * and every test that renders was passed over there without a word.
 */
const H264_ENCODERS: string[] = (() => {
  const src = readFileSync(path.join(REPO, 'crates/ovs-media/src/encoders.rs'), 'utf8')
  const list = /H264_CANDIDATES[^=]*=\s*\[([^\]]*)\]/.exec(src)?.[1] ?? ''
  const names = [...list.matchAll(/"([a-z0-9_]+)"/g)].map((m) => m[1]!)
  if (names.length === 0) throw new Error('no H264_CANDIDATES in crates/ovs-media/src/encoders.rs')
  return names
})()
export const hasH264Encoder = (() => {
  if (!hasFfmpeg) return false
  const r = spawnSync(ffmpegBin(), ['-hide_banner', '-encoders'], { windowsHide: true, encoding: 'utf8' })
  return H264_ENCODERS.some((e) => new RegExp(`\\b${e}\\b`).test(r.stdout))
})()

/** `describe.skipIf(skipUnless(...))`: skip when a tool is missing — never in strict mode, where the harness already threw. */
export const skipUnless = (...have: boolean[]): boolean => !have.every(Boolean)

if (REQUIRE_MEDIA) {
  const missing = [
    !hasFfmpeg && `ffmpeg (${ffmpegBin()}; set OVS_FFMPEG)`,
    !hasFfprobe && `ffprobe (${ffprobeBin()}; set OVS_FFPROBE)`,
    hasFfmpeg && !hasH264Encoder && `an allowed H.264 encoder in ${ffmpegBin()} (${H264_ENCODERS.join(', ')})`,
    !hasChrome && `Chrome (${chromePath()}; set OVS_CHROME or run pnpm fetch:chrome)`,
  ].filter(Boolean)
  if (missing.length) throw new Error(`CONTRACT_REQUIRE_MEDIA=1: media cases would be skipped, missing: ${missing.join('; ')}`)
}
