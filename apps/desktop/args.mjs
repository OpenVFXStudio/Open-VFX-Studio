// What electron-builder is given (package.mjs).

/**
 * electron-builder's arguments for what `pnpm run dist` was given.
 *
 * pnpm hands on the `--` that people (and release.yml) write before a script's own arguments, and electron-builder takes
 * every word after one for a name it has no use for, without a word about it: `-- --publish never` was no `--publish` at
 * all. And packing publishes nothing unless told to: left out, electron-builder decides by itself, and on a build server
 * with a tag it would.
 */
export function builderArgs(given) {
  const own = given.filter((a) => a !== '--')
  const publish = own.some((a) => a === '-p' || /^--publish(=|$)/.test(a)) ? [] : ['--publish', 'never']
  return ['--win', '--config', 'electron-builder.yml', ...own, ...publish]
}
