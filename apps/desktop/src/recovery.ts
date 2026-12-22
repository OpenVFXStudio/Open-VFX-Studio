// Crash handling in the shell (main.ts wires it): restarting a core that died, writing reports for a window or GPU
// process that died, and finding the project to reopen. Reports use the core's shape (crates/ovs-core/src/crash.rs)
// and folder (<OVS home>/crashes), so the studio lists them all the same way. They stay on this computer.
import { randomUUID } from 'node:crypto'
import { existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import path from 'node:path'

/** At most this many core restarts within RESTART_WINDOW_MS; more is a crash loop, and the shell stops trying. */
export const MAX_RESTARTS = 3
export const RESTART_WINDOW_MS = 60_000

export function restartAllowed(previous: readonly number[], now: number): boolean {
  return previous.filter((t) => now - t < RESTART_WINDOW_MS).length < MAX_RESTARTS
}

/**
 * Watches a core this shell reused (it did not start it, so it gets no exit event): calls onGone once when its process
 * is gone, after which the shell starts its own core (Restart core in developer mode, or a crash). Returns stop().
 */
export function watchProcess(pid: number, isAlive: (pid: number) => boolean, onGone: () => void, intervalMs = 1000): () => void {
  const timer = setInterval(() => {
    if (isAlive(pid)) return
    clearInterval(timer)
    onGone()
  }, intervalMs)
  timer.unref?.()
  return () => clearInterval(timer)
}

export type CrashReport = {
  id: string
  kind: string
  at: string
  version: string
  os: string
  arch: string
  message: string
  context: Record<string, unknown>
  seen: boolean
}

/** Rust's std::env::consts names, as the core writes them. */
const rustOs = (p: NodeJS.Platform): string => (p === 'win32' ? 'windows' : p === 'darwin' ? 'macos' : p)
const rustArch = (a: string): string => (a === 'x64' ? 'x86_64' : a === 'arm64' ? 'aarch64' : a)

/** A report for a window or helper process that died. The page URL is kept without its query (the API token). `helper`: only a
 *  process Chrome starts again by itself (graphics, sound): OVS went on, so the next start does not say that it closed. */
export function windowCrashReport(o: { what: string; reason: string; exitCode: number; version: string; url?: string; helper?: boolean }, now = new Date()): CrashReport {
  const at = now.toISOString()
  const context: Record<string, unknown> = { reason: o.reason, exitCode: o.exitCode }
  if (o.url) {
    try {
      const u = new URL(o.url)
      context.url = `${u.origin}${u.pathname}`
    } catch {
      /* not a URL: left out */
    }
  }
  return {
    id: `${at.replace(/[:.]/g, '-')}-window-${randomUUID().slice(0, 8)}`,
    kind: 'window',
    at,
    version: o.version,
    os: rustOs(process.platform),
    arch: rustArch(process.arch),
    message: `${o.what.charAt(0).toUpperCase()}${o.what.slice(1)} closed unexpectedly (${o.reason}).`,
    context,
    seen: o.helper === true,
  }
}

export async function writeCrashReport(home: string, r: CrashReport): Promise<string> {
  const dir = path.join(home, 'crashes')
  mkdirSync(dir, { recursive: true })
  const file = path.join(dir, `${r.id}.json`)
  writeFileSync(file, JSON.stringify(r, null, 2))
  return file
}

/** The newest recent project (<home>/recent.json, kept by the core) whose folder still holds a project. */
export function lastProject(home: string): string | null {
  try {
    const list = JSON.parse(readFileSync(path.join(home, 'recent.json'), 'utf8')) as { dir?: unknown }[]
    for (const p of list) if (typeof p.dir === 'string' && existsSync(path.join(p.dir, 'project.json'))) return p.dir
  } catch {
    /* none yet */
  }
  return null
}

/** How to open this app again: the packaged exe, or in dev Electron with the app folder. */
export type AppLaunch = { command: string; args: string[] }

export function appLaunch(o: { packaged: boolean; execPath: string; appPath: string }): AppLaunch {
  return o.packaged ? { command: o.execPath, args: [] } : { command: o.execPath, args: [o.appPath] }
}

/**
 * <OVS home>/app.json: an agent that needs OVS while it is closed opens this window with it (`ovs mcp`, open_ovs in
 * crates/ovs-core/src/spawn_core.rs) instead of starting a hidden core. Rewritten on every start, so it names the
 * app that ran last. An update sets it aside as app.json.updating while it runs (installer.nsh), so agents do not reopen
 * OVS from the folder being replaced; a start drops what an update that gave up left.
 */
export function writeAppFile(home: string, launch: AppLaunch): void {
  mkdirSync(home, { recursive: true })
  writeFileSync(path.join(home, 'app.json'), JSON.stringify(launch, null, 2))
  rmSync(path.join(home, 'app.json.updating'), { force: true })
}

/** Before an update runs: app.json goes aside (as installer.nsh does), so agents do not reopen OVS meanwhile. */
export function setAppFileAside(home: string): void {
  try {
    renameSync(path.join(home, 'app.json'), path.join(home, 'app.json.updating'))
  } catch {
    /* none: nothing to set aside */
  }
}
