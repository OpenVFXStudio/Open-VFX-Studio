// Where the shell finds the core and the files the core needs. Packaged builds keep each resource by name in
// process.resourcesPath (installer layout: plan 5); dev runs use the workspace's build outputs. Lookups go by name,
// never through a closed list, so a later sidecar (e.g. `uv` for the local-model runner) just sits beside the others.
import { existsSync, realpathSync } from 'node:fs'
import path from 'node:path'

export type ResourceContext = {
  /** isPackaged() (packaged.ts) */
  packaged: boolean
  /** process.resourcesPath (packaged builds) */
  resourcesPath: string
  /** the workspace root (dev runs) */
  repoRoot: string
  platform: NodeJS.Platform
  arch: string
}

export type Resources = {
  ovsBin: string
  studioDist: string
  sceneRuntime: string
  chromeShell: string
  /** undefined in dev when the workspace has no esbuild for this platform (the core then reports it missing) */
  esbuild: string | undefined
}

const exe = (ctx: ResourceContext, name: string) => (ctx.platform === 'win32' ? `${name}.exe` : name)

/** Dev locations of the resources the workspace builds itself; anything else lives in `<repo>/.cache/<file>`. */
function devPath(ctx: ResourceContext, name: string, file: string): string {
  const r = ctx.repoRoot
  switch (name) {
    case 'ovs':
      return path.join(r, 'target', 'release', file)
    case 'studio':
      return path.join(r, 'apps', 'studio', 'dist')
    case 'scene-runtime.js':
      return path.join(r, 'packages', 'scene', 'dist', 'scene-runtime.js')
    default:
      return path.join(r, '.cache', file) // chrome-headless-shell (scripts/fetch-chrome-headless-shell.mjs), sidecars
  }
}

/** A file or folder resource by name: `<resources>/<name>` packaged, its workspace location in dev. */
export function resource(name: string, ctx: ResourceContext): string {
  return ctx.packaged ? path.join(ctx.resourcesPath, name) : devPath(ctx, name, name)
}

/** An executable resource by name (`.exe` added on Windows). */
export function executable(name: string, ctx: ResourceContext): string {
  const file = exe(ctx, name)
  return ctx.packaged ? path.join(ctx.resourcesPath, file) : devPath(ctx, name, file)
}

/** Chrome for Testing platform folder names (as scripts/fetch-chrome-headless-shell.mjs and the core use them). */
function chromePlatform(ctx: ResourceContext): string {
  if (ctx.platform === 'win32') return 'win64'
  if (ctx.platform === 'darwin') return ctx.arch === 'arm64' ? 'mac-arm64' : 'mac-x64'
  return 'linux64'
}

/** Dev esbuild: the workspace's pnpm `@esbuild/<platform>` package next to the esbuild that @ovs/scene uses. */
function devEsbuild(ctx: ResourceContext): string | undefined {
  const bin = ctx.platform === 'win32' ? 'esbuild.exe' : path.join('bin', 'esbuild')
  for (const pkg of [path.join(ctx.repoRoot, 'packages', 'scene', 'node_modules', 'esbuild'), path.join(ctx.repoRoot, 'node_modules', 'esbuild')]) {
    try {
      const cand = path.join(path.dirname(realpathSync(pkg)), '@esbuild', `${ctx.platform}-${ctx.arch}`, bin)
      if (existsSync(cand)) return cand
    } catch {
      /* not installed here */
    }
  }
  return undefined
}

export function resolveResources(ctx: ResourceContext): Resources {
  return {
    ovsBin: executable('ovs', ctx),
    studioDist: resource('studio', ctx),
    sceneRuntime: resource('scene-runtime.js', ctx),
    chromeShell: path.join(resource('chrome-headless-shell', ctx), chromePlatform(ctx), exe(ctx, 'chrome-headless-shell')),
    esbuild: ctx.packaged ? executable('esbuild', ctx) : devEsbuild(ctx),
  }
}

/**
 * The env the core reads, for the resources that exist. A missing one is left unset so the core falls back to its
 * own lookup (a set-but-missing `OVS_CHROME` would instead be a hard MissingTool error).
 */
export function coreEnv(res: Resources, exists: (p: string) => boolean = existsSync): Record<string, string> {
  const env: Record<string, string> = {}
  const put = (k: string, v: string | undefined) => {
    if (v && exists(v)) env[k] = v
  }
  put('OVS_STUDIO_DIST', res.studioDist)
  put('OVS_SCENE_RUNTIME', res.sceneRuntime)
  put('OVS_CHROME', res.chromeShell)
  put('OVS_ESBUILD', res.esbuild)
  return env
}
