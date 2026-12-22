#!/usr/bin/env node
// Builds a test installer of the desktop app under its own identity, for the update checks in run.mjs: app id
// studio.openvfx.updatetest, package name ovs-update-test (settings, single-instance lock and updater cache of its own),
// product name "OVS Update Test", no shortcuts, no compression (fast), and an uninstall that removes nothing from
// any OVS home (test-include.mjs). Installing it never touches a real Open VFX
// Studio install, its registry keys, shortcuts or settings. Nothing is published.
//   node scripts/updater-e2e/build.mjs <version> <outDir>      e.g. 0.1.6-test.1 C:\Temp\ovs-e2e\old
// Builds what is checked out: build the core, studio and scene runtime first (pnpm --filter desktop run dist does all;
// this script runs only the shell build and electron-builder). For an "old" installer, run it in a worktree at the old
// commit.
import { execFileSync } from 'node:child_process'
import { copyFileSync, mkdirSync, readFileSync, realpathSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { packFfmpeg } from '../../apps/desktop/ffmpeg.mjs'
import { testInclude } from './test-include.mjs'

const [version, outDir] = process.argv.slice(2)
if (!version || !outDir || !/-test\./.test(version)) {
  console.error('usage: node scripts/updater-e2e/build.mjs <version with -test.N> <outDir>')
  process.exit(2)
}
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..')
const desktop = path.join(root, 'apps', 'desktop')

// esbuild for scene files, as apps/desktop/package.mjs copies it.
const sceneRequire = createRequire(path.join(root, 'packages', 'scene', 'package.json'))
const esbuildPkg = path.dirname(realpathSync(sceneRequire.resolve('esbuild/package.json')))
mkdirSync(path.join(desktop, 'build'), { recursive: true })
copyFileSync(path.join(path.dirname(esbuildPkg), '@esbuild', `win32-${process.arch}`, 'esbuild.exe'), path.join(desktop, 'build', 'esbuild.exe'))

// ffmpeg, as apps/desktop/package.mjs packs it.
packFfmpeg({ root, desktop, platform: `win32-${process.arch}` })

// The installer additions, with an uninstall that removes nothing from any OVS home (test-include.mjs).
mkdirSync(path.resolve(outDir), { recursive: true })
const include = path.join(path.resolve(outDir), 'installer-test.nsh')
writeFileSync(include, testInclude(readFileSync(path.join(desktop, 'installer.nsh'), 'utf8')))

execFileSync(process.execPath, ['build.mjs'], { cwd: desktop, stdio: 'inherit' })
const builder = createRequire(path.join(desktop, 'package.json')).resolve('electron-builder/cli.js')
execFileSync(
  process.execPath,
  [
    builder,
    '--win',
    '--config',
    'electron-builder.yml',
    '--publish',
    'never',
    `-c.extraMetadata.version=${version}`,
    '-c.extraMetadata.name=ovs-update-test',
    '-c.appId=studio.openvfx.updatetest',
    '-c.productName=OVS Update Test',
    '-c.nsis.createDesktopShortcut=false',
    '-c.nsis.createStartMenuShortcut=false',
    '-c.nsis.shortcutName=OVS Update Test',
    '-c.nsis.artifactName=OVS-Update-Test-Setup-${version}.exe',
    '-c.compression=store',
    `-c.nsis.include=${include}`,
    `-c.directories.output=${path.resolve(outDir)}`,
  ],
  { cwd: desktop, stdio: 'inherit' },
)
console.log(`built ${version} into ${path.resolve(outDir)}`)
