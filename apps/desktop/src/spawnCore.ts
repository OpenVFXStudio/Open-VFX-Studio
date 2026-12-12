// Runs the Rust core as a child process. The first half is a generic child-process helper (spawn with env + args and a
// stdin lifeline, wait for a ready predicate, keep a stderr tail, stop gracefully then hard); startCoreChild is the
// core-specific use.
import { spawn, type ChildProcess } from 'node:child_process'
import { readFileSync, rmSync } from 'node:fs'
import { ovsHome, sessionFile, type CoreHealth, type CoreSession } from './chooseCore.js'
import { coreEnv, type Resources } from './resources.js'

/** A child that failed to come up; `stderrTail` is the end of what it wrote to stderr. */
export class ChildStartError extends Error {
  constructor(
    message: string,
    readonly stderrTail: string,
  ) {
    super(stderrTail ? `${message}\n\n${stderrTail}` : message)
    this.name = 'ChildStartError'
  }
}

export type SpawnedChild = {
  child: ChildProcess
  /** The last lines the child wrote to stderr. */
  stderrTail(): string
  /** Resolves once the child is gone (or failed to spawn). */
  exited: Promise<void>
  hasExited(): boolean
  /** Asks the child to exit by closing its stdin (the lifeline), then kills it if it is still running after `graceMs`. */
  stop(graceMs?: number): Promise<void>
}

const TAIL_CHARS = 4000

/**
 * How long stop() waits for a graceful exit before killing the core. Longer than the core's own 5 s drain timeout
 * (crates/ovs-core/src/server.rs `shutdown`), so a core that is flushing saves is not killed mid-write.
 */
export const DEFAULT_STOP_GRACE_MS = 8000

/**
 * Spawns `cmd` with a stdin pipe it is expected to treat as its parent lifeline (`ovs core --exit-on-stdin-eof`): the
 * child shuts down gracefully once stdin reaches EOF. stop() closes the pipe; if this process dies instead (an Electron
 * crash), the OS closes it, so the child never outlives its shell. Nothing is ever written to it.
 */
export function spawnChild(cmd: string, args: string[], opts: { env: NodeJS.ProcessEnv; cwd?: string }): SpawnedChild {
  const child = spawn(cmd, args, { env: opts.env, cwd: opts.cwd, stdio: ['pipe', 'pipe', 'pipe'], windowsHide: true })
  child.stdin?.on('error', () => undefined) // EPIPE once the child is gone
  let tail = ''
  let spawnError: Error | null = null
  let gone = false
  child.stdout?.resume()
  child.stderr?.setEncoding('utf8')
  child.stderr?.on('data', (s: string) => {
    tail = (tail + s).slice(-TAIL_CHARS)
  })
  const exited = new Promise<void>((resolve) => {
    child.once('exit', () => resolve())
    child.once('error', (e) => {
      spawnError = e
      resolve()
    })
  }).then(() => {
    gone = true
  })
  const stderrTail = () => {
    const lines = tail.trimEnd().split(/\r?\n/).slice(-20).join('\n')
    return spawnError ? `${lines}\n${spawnError.message}`.trim() : lines
  }
  const stop = async (graceMs = DEFAULT_STOP_GRACE_MS) => {
    if (gone) return
    closeLifeline(child)
    if (await settlesWithin(exited, graceMs)) return
    child.kill('SIGKILL') // TerminateProcess on Windows
    await settlesWithin(exited, 5000)
  }
  return { child, stderrTail, exited, hasExited: () => gone, stop }
}

async function settlesWithin(p: Promise<unknown>, ms: number): Promise<boolean> {
  let timer: NodeJS.Timeout | undefined
  const timeout = new Promise<false>((r) => (timer = setTimeout(() => r(false), ms)))
  try {
    return await Promise.race([p.then(() => true as const), timeout])
  } finally {
    clearTimeout(timer)
  }
}

/**
 * Closes the child's stdin: with `--exit-on-stdin-eof` the core shuts down as on Ctrl+C (saves flushed, session file
 * removed). The same on every platform, with no helper process; this replaced the Windows-only PowerShell Ctrl+Break
 * path, which Constrained Language Mode turned into a hard kill. A child that ignores it is killed after the grace
 * period by stop().
 */
export function closeLifeline(child: ChildProcess): void {
  if (child.stdin && !child.stdin.destroyed) child.stdin.destroy()
}

/**
 * Polls `probe` until it yields a value. Rejects with the stderr tail (and kills the child) when the child exits
 * first or `timeoutMs` passes. Probe errors count as "not ready yet".
 */
export async function waitUntilReady<T>(
  c: SpawnedChild,
  probe: () => Promise<T | undefined>,
  opts: { name: string; timeoutMs: number; intervalMs?: number },
): Promise<T> {
  const deadline = Date.now() + opts.timeoutMs
  for (;;) {
    if (c.hasExited()) {
      const code = c.child.exitCode
      throw new ChildStartError(code === null ? `${opts.name} could not be started` : `${opts.name} exited with code ${code} during startup`, c.stderrTail())
    }
    const v = await probe().catch(() => undefined)
    if (v !== undefined) return v
    if (Date.now() >= deadline) {
      c.child.kill('SIGKILL')
      await settlesWithin(c.exited, 5000)
      throw new ChildStartError(`${opts.name} did not become ready within ${opts.timeoutMs / 1000} s`, c.stderrTail())
    }
    await Promise.race([new Promise((r) => setTimeout(r, opts.intervalMs ?? 100)), c.exited])
  }
}

/** GET /api/health with the session token: its JSON answer (`{}` when the body is not JSON), or undefined unless 2xx. */
export async function coreHealth(s: CoreSession, timeoutMs = 2000): Promise<CoreHealth | undefined> {
  const res = await fetch(`http://127.0.0.1:${s.port}/api/health`, { headers: { Authorization: `Bearer ${s.token}` }, signal: AbortSignal.timeout(timeoutMs) })
  if (!res.ok) {
    await res.body?.cancel()
    return undefined
  }
  const body: unknown = await res.json().catch(() => ({}))
  return body !== null && typeof body === 'object' ? (body as CoreHealth) : {}
}

function readSession(file: string): CoreSession | undefined {
  try {
    const s = JSON.parse(readFileSync(file, 'utf8')) as CoreSession
    return typeof s?.port === 'number' && typeof s.token === 'string' && typeof s.pid === 'number' ? s : undefined
  } catch {
    return undefined
  }
}

/** Removes the session file only while it still names `pid` (a hard-killed core on Windows leaves it behind). */
function removeSessionOf(file: string, pid: number | undefined): void {
  if (pid !== undefined && readSession(file)?.pid === pid) rmSync(file, { force: true })
}

export type StartCoreOpts = {
  /** OVS home the core uses (default: env OVS_HOME, else ~/.ovs) */
  home?: string
  /** base env for the child (default process.env) */
  env?: NodeJS.ProcessEnv
  /** startup timeout (default 15 s) */
  timeoutMs?: number
  /** how long stop() waits for a graceful exit before killing (default DEFAULT_STOP_GRACE_MS, 8 s) */
  graceMs?: number
  /** args placed before `core …` (tests run a node script as the "ovs" binary) */
  argvPrefix?: string[]
  /** existence check for the resource env (tests) */
  exists?: (p: string) => boolean
}

export type CoreChild = { session: CoreSession; child: ChildProcess; stop(): Promise<void> }

/**
 * Spawns `ovs core --headless --port 0 --exit-on-stdin-eof` with the resource env and waits until the session file
 * names the child's pid and /api/health answers. stop() shuts the core down and then removes the session file if it is still ours.
 */
export async function startCoreChild(res: Resources, opts: StartCoreOpts = {}): Promise<CoreChild> {
  const base = opts.env ?? process.env
  const home = opts.home ?? ovsHome(base)
  const file = sessionFile(home)
  const env = { ...base, ...coreEnv(res, opts.exists), OVS_HOME: home }
  const c = spawnChild(res.ovsBin, [...(opts.argvPrefix ?? []), 'core', '--headless', '--port', '0', '--exit-on-stdin-eof'], { env })
  const pid = c.child.pid
  try {
    const session = await waitUntilReady(
      c,
      async () => {
        const s = readSession(file)
        return s && s.pid === pid && (await coreHealth(s, 1000)) ? s : undefined
      },
      { name: 'The OVS core', timeoutMs: opts.timeoutMs ?? 15_000 },
    )
    let stopping: Promise<void> | undefined
    const stop = () =>
      (stopping ??= c.stop(opts.graceMs ?? DEFAULT_STOP_GRACE_MS).then(() => removeSessionOf(file, pid)))
    return { session, child: c.child, stop }
  } catch (e) {
    removeSessionOf(file, pid)
    throw e
  }
}
