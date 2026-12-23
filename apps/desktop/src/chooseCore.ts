// Pure decision: attach to an already-running core, or start one (as a child process, see spawnCore.ts).
import { readFile } from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'

/** `version` is additive (cores older than the field do not write it). */
export type CoreSession = { port: number; token: string; pid: number; version?: string }
export type CoreChoice = { action: 'reuse'; session: CoreSession } | { action: 'start' }
/** The parts of the core's GET /api/health answer the shell looks at; `version` is absent on cores older than it. */
export type CoreHealth = { ok?: boolean; version?: string }

/** Where new projects go before there are any (the core's `OVS_VIDEOS`): the system's Videos folder, which may lie on
 *  another drive or in OneDrive. A run with a home of its own keeps to that home. */
export function videosDir(env: NodeJS.ProcessEnv, packaged: boolean, system: () => string): string | undefined {
  if (env.OVS_VIDEOS) return env.OVS_VIDEOS
  if (!packaged && env.OVS_HOME) return path.join(env.OVS_HOME, 'Videos')
  try {
    return system() || undefined
  } catch {
    return undefined // the core looks in the home folder
  }
}

/** The core's home: env OVS_HOME (non-empty), else ~/.ovs (as the core resolves it). */
export function ovsHome(env: NodeJS.ProcessEnv = process.env): string {
  return env.OVS_HOME ? env.OVS_HOME : path.join(os.homedir(), '.ovs')
}

/** <OVS home>/session.json = { port, token, pid, version? }, written by the core once it listens. */
export function sessionFile(home: string = ovsHome()): string {
  return path.join(home, 'session.json')
}

export function pidAlive(pid: number): boolean {
  try {
    process.kill(pid, 0)
    return true
  } catch (e) {
    return (e as NodeJS.ErrnoException).code === 'EPERM'
  }
}

/**
 * 'reuse' only when the session file parses, its pid is alive, health() answers and that answer reports `version`
 * (the shell's own version: shell and core ship together). A core of any other version, or one too old to report a
 * version, is never reused: the shell starts its own child core on a free port, which takes over session.json, and
 * leaves the old core running (it may serve another shell or terminal, has no way to be asked to stop, and killing it
 * could lose unsaved work; a core the shell started itself exits with its shell through the stdin lifeline).
 */
export async function chooseCore(
  sessionFile: string,
  health: (s: CoreSession) => Promise<CoreHealth | undefined>,
  version: string,
  isAlive: (pid: number) => boolean = pidAlive,
): Promise<CoreChoice> {
  let s: CoreSession
  try {
    s = JSON.parse(await readFile(sessionFile, 'utf8')) as CoreSession
  } catch {
    return { action: 'start' }
  }
  if (typeof s?.port !== 'number' || typeof s.token !== 'string' || typeof s.pid !== 'number') return { action: 'start' }
  if (!isAlive(s.pid)) return { action: 'start' }
  try {
    const h = await health(s)
    return h?.version === version ? { action: 'reuse', session: s } : { action: 'start' }
  } catch {
    return { action: 'start' }
  }
}
