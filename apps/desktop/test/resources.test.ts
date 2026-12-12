import path from 'node:path'
import { describe, expect, it } from 'vitest'
import { coreEnv, executable, resolveResources, resource, type ResourceContext } from '../src/resources.js'

const win = (packaged: boolean): ResourceContext => ({
  packaged,
  resourcesPath: 'C:/Program Files/OVS/resources',
  repoRoot: 'C:/src/내 영상 프로젝트/ovs',
  platform: 'win32',
  arch: 'x64',
})
const mac = (packaged: boolean): ResourceContext => ({
  packaged,
  resourcesPath: '/Applications/OVS.app/Contents/Resources',
  repoRoot: '/src/ovs',
  platform: 'darwin',
  arch: 'arm64',
})
const p = (...parts: string[]) => path.join(...parts)

describe('resolveResources', () => {
  it('packaged (Windows): everything sits in process.resourcesPath', () => {
    const r = 'C:/Program Files/OVS/resources'
    expect(resolveResources(win(true))).toEqual({
      ovsBin: p(r, 'ovs.exe'),
      studioDist: p(r, 'studio'),
      sceneRuntime: p(r, 'scene-runtime.js'),
      chromeShell: p(r, 'chrome-headless-shell', 'win64', 'chrome-headless-shell.exe'),
      esbuild: p(r, 'esbuild.exe'),
    })
  })

  it('dev (Windows): release build, studio dist, scene dist, the fetched chrome cache', () => {
    const root = 'C:/src/내 영상 프로젝트/ovs'
    const r = resolveResources(win(false))
    expect(r.ovsBin).toBe(p(root, 'target', 'release', 'ovs.exe'))
    expect(r.studioDist).toBe(p(root, 'apps', 'studio', 'dist'))
    expect(r.sceneRuntime).toBe(p(root, 'packages', 'scene', 'dist', 'scene-runtime.js'))
    expect(r.chromeShell).toBe(p(root, '.cache', 'chrome-headless-shell', 'win64', 'chrome-headless-shell.exe'))
    // esbuild: the workspace copy (pnpm's @esbuild/<platform> package), or undefined when not installed here
    if (r.esbuild !== undefined) expect(r.esbuild).toMatch(/esbuild\.exe$/)
  })

  it('packaged and dev on macOS: no .exe, mac platform folder for chrome', () => {
    const r = '/Applications/OVS.app/Contents/Resources'
    expect(resolveResources(mac(true))).toEqual({
      ovsBin: p(r, 'ovs'),
      studioDist: p(r, 'studio'),
      sceneRuntime: p(r, 'scene-runtime.js'),
      chromeShell: p(r, 'chrome-headless-shell', 'mac-arm64', 'chrome-headless-shell'),
      esbuild: p(r, 'esbuild'),
    })
    expect(resolveResources(mac(false)).chromeShell).toBe(p('/src/ovs', '.cache', 'chrome-headless-shell', 'mac-arm64', 'chrome-headless-shell'))
  })

  it('looks resources up by name, so a later sidecar (uv) needs no list change', () => {
    expect(executable('uv', win(true))).toBe(p('C:/Program Files/OVS/resources', 'uv.exe'))
    expect(executable('uv', win(false))).toBe(p('C:/src/내 영상 프로젝트/ovs', '.cache', 'uv.exe'))
    expect(executable('uv', mac(true))).toBe(p('/Applications/OVS.app/Contents/Resources', 'uv'))
    expect(resource('models', win(true))).toBe(p('C:/Program Files/OVS/resources', 'models'))
    expect(resource('models', win(false))).toBe(p('C:/src/내 영상 프로젝트/ovs', '.cache', 'models'))
    // known names keep their dev locations
    expect(resource('studio', win(false))).toBe(p('C:/src/내 영상 프로젝트/ovs', 'apps', 'studio', 'dist'))
    expect(executable('ovs', win(false))).toBe(p('C:/src/내 영상 프로젝트/ovs', 'target', 'release', 'ovs.exe'))
  })

  it('coreEnv passes only resources that exist (a set-but-missing OVS_CHROME would block the core fallback)', () => {
    const res = resolveResources(win(true))
    const env = coreEnv(res, (f) => f === res.studioDist || f === res.chromeShell)
    expect(env).toEqual({ OVS_STUDIO_DIST: res.studioDist, OVS_CHROME: res.chromeShell })
    const all = coreEnv(res, () => true)
    expect(all).toEqual({
      OVS_STUDIO_DIST: res.studioDist,
      OVS_SCENE_RUNTIME: res.sceneRuntime,
      OVS_CHROME: res.chromeShell,
      OVS_ESBUILD: res.esbuild,
    })
  })
})
