// What packing (package.mjs) differs in from system to system, and what electron-builder is given.

/** The app this computer packs: always the one it runs itself, as the core is built for it here. */
export function packOf(platform, arch) {
  if (platform === 'win32') return { flag: '--win', platform: `win32-${arch}`, esbuild: 'esbuild.exe', packed: 'esbuild.exe' }
  if (platform === 'darwin' && arch !== 'arm64') throw new Error('The Mac app is for Apple chips (arm64) only.')
  if (platform === 'darwin') return { flag: '--mac', platform: 'darwin-arm64', esbuild: 'bin/esbuild', packed: 'esbuild' }
  throw new Error('OVS is packed on Windows and Mac only.')
}

/**
 * electron-builder's arguments for what `pnpm run dist` was given.
 *
 * pnpm hands on the `--` that people (and release.yml) write before a script's own arguments, and electron-builder takes
 * every word after one for a name it has no use for, without a word about it: `-- --publish never` was no `--publish` at
 * all. And packing publishes nothing unless told to: left out, electron-builder decides by itself, and on a build server
 * with a tag it would.
 */
export function builderArgs(given, platform = 'win32') {
  const own = given.filter((a) => a !== '--')
  const publish = own.some((a) => a === '-p' || /^--publish(=|$)/.test(a)) ? [] : ['--publish', 'never']
  // The Electron that is installed, checked by pnpm's lock file, instead of another download of it.
  const electron = platform === 'darwin' ? ['-c.electronDist=node_modules/electron/dist'] : []
  return [platform === 'darwin' ? '--mac' : '--win', '--config', 'electron-builder.yml', ...electron, ...own, ...publish]
}
