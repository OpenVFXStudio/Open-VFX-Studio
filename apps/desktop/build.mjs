// Bundles the Electron main + preload (CJS, as Electron's sandboxed preload requires) into dist/.
// The shell has no core code: it runs the Rust `ovs` binary as a child process (src/spawnCore.ts).
import { build } from 'esbuild'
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
