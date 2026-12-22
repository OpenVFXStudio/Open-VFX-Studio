// Bundles the Electron main + preload (CJS, as Electron's sandboxed preload requires) into dist/.
// The shell has no core code: it runs the Rust `ovs` binary as a child process (src/spawnCore.ts).
import { build } from 'esbuild'
import { mkdirSync, writeFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

const here = (p) => fileURLToPath(new URL(p, import.meta.url))
await build({
  entryPoints: { main: here('src/main.ts'), preload: here('src/preload.ts'), recorderPreload: here('src/recorderPreload.ts') },
  outdir: here('dist'),
  outExtension: { '.js': '.cjs' },
  bundle: true,
  platform: 'node',
  format: 'cjs',
  target: 'node22',
  external: ['electron'],
  logLevel: 'warning',
})

// What the installer asks, in every language (src/installerWords.ts), as the NSIS file installer.nsh reads.
const words = await build({ entryPoints: [here('src/installerWords.ts')], bundle: true, write: false, platform: 'node', format: 'esm' })
const { installerNsh } = await import(`data:text/javascript;base64,${Buffer.from(words.outputFiles[0].contents).toString('base64')}`)
mkdirSync(here('build'), { recursive: true })
writeFileSync(here('build/installer-words.nsh'), installerNsh())
