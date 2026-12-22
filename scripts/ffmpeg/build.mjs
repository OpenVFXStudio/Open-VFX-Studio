#!/usr/bin/env node
// Builds OVS's own ffmpeg for the system it runs on, out of the pinned sources, into .cache/ffmpeg/<platform>/ (what
// the installer packs) and writes the source archive that goes beside the installer.
//
// node scripts/ffmpeg/build.mjs [--download] [--sources <dir>] [--work <dir>] [--jobs N] [--keep] [--without-clang] [--key]
//   --download       fetch what is missing (otherwise nothing touches the network)
//   --sources <dir>  where the fetched files are, one folder per part (default .cache/ffmpeg-build/sources)
//   --work <dir>     where it builds (default .cache/ffmpeg-build/<platform>)
//   --without-clang  allow a build without clang: no scale_cuda. For trying things, not for a release.
//   --keep           go on with a build that stopped, and show everything that is broken. Not for a release.
//   --only a,b       with --keep: only these steps of build.sh, and no packing
//   --key            only print the recipe's hash
import { spawnSync } from 'node:child_process'
import { copyFileSync, cpSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { HERE, NOT_FOR_RELEASE, configureFlags, features, recipe, recipeKey, sha256 } from './lib.mjs'
import { getSources, licenceText, unpack } from './sources.mjs'

const args = process.argv.slice(2)
const flag = (name) => args.includes(`--${name}`)
const value = (name, or) => (flag(name) ? args[args.indexOf(`--${name}`) + 1] : or)
const root = path.resolve(HERE, '..', '..')
const platform = `${process.platform}-${process.arch}`
const win = process.platform === 'win32'

if (flag('key')) {
  console.log(recipeKey())
  process.exit(0)
}

/** Visual Studio's variables, as vcvarsall.bat sets them, and the clang, cmake and ninja that come with it. */
function windowsEnv() {
  const pf = process.env['ProgramFiles(x86)'] ?? 'C:\\Program Files (x86)'
  const vswhere = path.join(pf, 'Microsoft Visual Studio', 'Installer', 'vswhere.exe')
  const found = spawnSync(vswhere, ['-latest', '-products', '*', '-requires', 'Microsoft.VisualStudio.Component.VC.Tools.x86.x64', '-property', 'installationPath'], { encoding: 'utf8' })
  const vs = found.stdout?.trim()
  if (!vs) throw new Error('Visual Studio with the C++ tools is needed')
  const bat = path.join(vs, 'VC', 'Auxiliary', 'Build', 'vcvars64.bat')
  const set = spawnSync(`"${bat}" >nul && set`, { shell: true, encoding: 'utf8', maxBuffer: 1 << 24 })
  const env = Object.fromEntries(set.stdout.split(/\r?\n/).filter((l) => l.indexOf('=') > 0).map((l) => [l.slice(0, l.indexOf('=')), l.slice(l.indexOf('=') + 1)]))
  const pathName = Object.keys(env).find((k) => k.toLowerCase() === 'path')
  const cmake = path.join(vs, 'Common7', 'IDE', 'CommonExtensions', 'Microsoft', 'CMake')
  const more = [path.join(vs, 'VC', 'Tools', 'Llvm', 'x64', 'bin'), path.join(cmake, 'CMake', 'bin'), path.join(cmake, 'Ninja')].filter((d) => existsSync(d))
  env[pathName] = `${env[pathName]};${more.join(';')}`
  // English, plain messages: ffmpeg prints the compiler's name in -version.
  return { ...env, VSLANG: '1033' }
}

const bash = win ? path.join(process.env.ProgramFiles ?? 'C:\\Program Files', 'Git', 'usr', 'bin', 'bash.exe') : 'bash'
const slashes = (p) => p.replace(/\\/g, '/')

async function main() {
  if (!features.platforms[platform]) throw new Error(`no ffmpeg recipe for ${platform}`)
  const build = path.join(root, '.cache', 'ffmpeg-build')
  const sources = path.resolve(value('sources', path.join(build, 'sources')))
  const work = path.resolve(value('work', path.join(build, platform)))
  const src = path.join(work, 'src')
  const out = path.join(work, 'out')

  const parts = await getSources(platform, sources, { download: flag('download') })
  if (!flag('keep')) {
    rmSync(out, { recursive: true, force: true })
    unpack(parts, sources, src)
  }

  const env = win ? windowsEnv() : { ...process.env }
  const clang = spawnSync('clang --version', { env, encoding: 'utf8', shell: true }).status === 0
  const needsClang = features.platforms[platform].enable.includes('cuda-llvm')
  if (needsClang && !clang && !flag('without-clang')) throw new Error('clang is needed for scale_cuda (--without-clang builds without it)')
  mkdirSync(work, { recursive: true })
  const flags = path.join(work, 'flags.txt')
  writeFileSync(flags, `${configureFlags(platform, { clang }).join('\n')}\n`)

  const script = path.join(work, 'build.sh')
  writeFileSync(script, readFileSync(path.join(HERE, 'build.sh'), 'utf8').replace(/\r\n/g, '\n'))
  const r = spawnSync(bash, [slashes(script)], {
    stdio: 'inherit',
    env: {
      ...env,
      PLATFORM: platform,
      RECIPE: slashes(HERE),
      SRC: slashes(src),
      OUT: slashes(out),
      FLAGS: slashes(flags),
      KEEP: flag('keep') ? '1' : '',
      ONLY: value('only', ''),
      JOBS: value('jobs', String(os.availableParallelism())),
    },
  })
  if (r.status !== 0) throw new Error(`build.sh ended with ${r.status ?? r.signal ?? r.error}`)
  const notFor = [flag('keep') && 'it went on from a stopped build (--keep)', needsClang && !clang && 'scale_cuda is missing (no clang)'].filter(Boolean)
  if (!flag('only')) pack(parts, sources, src, path.join(out, 'ffmpeg'), notFor)
}

/** `notFor`: why this build must not go out. Its manifest then names another build than apps/desktop/ffmpeg.json, so packing refuses it. */
function pack(parts, sources, src, made, notFor) {
  const to = path.join(root, '.cache', 'ffmpeg', platform)
  rmSync(to, { recursive: true, force: true })
  mkdirSync(path.join(to, 'bin'), { recursive: true })
  for (const f of readdirSync(path.join(made, 'bin')).sort()) {
    if (/^(ffmpeg|ffprobe)(\.exe)?$|\.dll$/.test(f)) copyFileSync(path.join(made, 'bin', f), path.join(to, 'bin', f))
  }

  const inside = parts.filter((p) => recipe.sources.includes(p))
  const ffmpeg = inside.find((p) => p.name === 'ffmpeg')
  writeFileSync(path.join(to, 'LICENSE.txt'), `${licenceText(src, ffmpeg)}\n`)
  const line = '='.repeat(100)
  writeFileSync(
    path.join(to, 'NOTICES.txt'),
    `${[
      `ffmpeg and ffprobe ${recipe.build}, built for Open VFX Studio from the makers' own sources.`,
      'FFmpeg is free software under the GNU Lesser General Public License, version 2.1 or later (LICENSE.txt). It was not changed.',
      'The sources, exactly as used, and the scripts that build them are beside the installer of this version at',
      `https://github.com/OpenVFXStudio/Open-VFX-Studio/releases, as ffmpeg-${recipe.build}-source.tar.`,
      'This software is based in part on the work of the Independent JPEG Group.',
      '',
      ...inside.map((p) => `- ${p.name} ${p.version}, ${p.maker}, ${p.licence}, ${p.url}`),
      ...inside.filter((p) => p !== ffmpeg).flatMap((p) => ['', line, `${p.name} ${p.version} (${p.licence})`, line, '', licenceText(src, p)]),
    ].join('\n')}\n`,
  )

  const files = {}
  for (const f of ['LICENSE.txt', 'NOTICES.txt', ...readdirSync(path.join(to, 'bin')).map((x) => `bin/${x}`)]) files[f] = sha256(path.join(to, f))
  writeFileSync(path.join(to, 'manifest.json'), `${JSON.stringify({ build: notFor.length ? NOT_FOR_RELEASE : recipe.build, recipe: recipeKey(), platform, files }, null, 2)}\n`)

  // One archive with every source of this build, as fetched, with the signatures and this folder.
  const name = `ffmpeg-${recipe.build}-source`
  const stage = path.join(root, '.cache', 'ffmpeg-source')
  rmSync(stage, { recursive: true, force: true })
  mkdirSync(path.join(stage, name), { recursive: true })
  for (const p of inside) {
    for (const f of [p.file, p.signature && path.basename(new URL(p.signature.url).pathname)].filter(Boolean)) {
      copyFileSync(path.join(sources, p.name, f), path.join(stage, name, f))
    }
  }
  cpSync(HERE, path.join(stage, name, 'recipe'), { recursive: true, filter: (f) => !f.endsWith('.test.ts') })
  const tar = win ? path.join(process.env.SystemRoot ?? 'C:\\Windows', 'System32', 'tar.exe') : 'tar'
  const r = spawnSync(tar, ['-cf', `${name}.tar`, name], { cwd: stage, stdio: 'inherit' })
  if (r.status !== 0) throw new Error('could not write the source archive')
  rmSync(path.join(stage, name), { recursive: true, force: true })
  console.log(`\n${to}\n${path.join(stage, `${name}.tar`)}`)
  if (notFor.length) console.log(`NOT FOR RELEASE: ${notFor.join('; ')}. The installer refuses this build.`)
}

main().catch((e) => {
  console.error(e.message ?? e)
  process.exit(1)
})
