// Bundles the Electron main + preload (CJS, as Electron's sandboxed preload requires) into dist/.
// The shell has no core code: it runs the Rust `ovs` binary as a child process (src/spawnCore.ts).
import { build } from 'esbuild'
import { copyFileSync, mkdirSync, writeFileSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const here = (p) => fileURLToPath(new URL(p, import.meta.url))
await build({
  entryPoints: { main: here('src/main.ts'), preload: here('src/preload.ts'), recorderPreload: here('src/recorderPreload.ts'), openingPreload: here('src/opening/preload.ts') },
  outdir: here('dist'),
  outExtension: { '.js': '.cjs' },
  bundle: true,
  platform: 'node',
  format: 'cjs',
  target: 'node22',
  external: ['electron'],
  logLevel: 'warning',
})

// The opening's page: a plain script, as a page from a file cannot load a module.
await build({ entryPoints: { opening: here('src/opening/page.ts') }, outdir: here('dist'), bundle: true, platform: 'browser', format: 'iife', target: 'chrome140', minify: true, loader: { '.glsl': 'text' }, logLevel: 'warning' })
copyFileSync(here('src/opening/page.html'), here('dist/opening.html'))

// What the installer asks, in every language (src/installerWords.ts), as the NSIS file installer.nsh reads.
const wordsOf = async (file) => {
  const words = await build({ entryPoints: [here(file)], bundle: true, write: false, platform: 'node', format: 'esm' })
  return import(`data:text/javascript;base64,${Buffer.from(words.outputFiles[0].contents).toString('base64')}`)
}
const { installerNsh } = await wordsOf('src/installerWords.ts')
mkdirSync(here('build'), { recursive: true })
writeFileSync(here('build/installer-words.nsh'), installerNsh())

// Why OVS wants the microphone and the like, as a Mac asks for them (src/permissionWords.ts).
const { permissionFiles } = await wordsOf('src/permissionWords.ts')
for (const [file, text] of Object.entries(permissionFiles())) {
  mkdirSync(path.dirname(here(`build/lproj/${file}`)), { recursive: true })
  writeFileSync(here(`build/lproj/${file}`), text)
}
