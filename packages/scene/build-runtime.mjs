// Builds dist/scene-runtime.js: React + react-dom + @ovs/scene (incl. the page protocol) as one IIFE, and
// dist/scene-html-runtime.js: the animation kit and the virtual clock that HTML scenes get (no React),
// dist/effect-runtime.js: the same on the jump clock plus ovs.input/output/props/shader, that effect pages get,
// dist/effect-host.js: the effect host page that runs a clip's chain of effect pages (render and preview), and
// dist/caption-runtime.js: the script of the page the render draws captions with a look in, and
// dist/scene-libs/<name>.js: the checked libraries (three, lottie-web, d3, animejs, motion) as one ES module each, which
// scenes use without installing anything (HTML scenes through an import map, React scenes through the bundler).
import { build } from 'esbuild'
import { existsSync } from 'node:fs'
import { mkdir, readFile, realpath, writeFile } from 'node:fs/promises'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const here = path.dirname(fileURLToPath(import.meta.url))
const dist = path.join(here, 'dist')
await mkdir(dist, { recursive: true })

const result = await build({
  entryPoints: [path.join(here, 'src', 'runtime-entry.ts')],
  outfile: path.join(dist, 'scene-runtime.js'),
  bundle: true,
  format: 'iife',
  platform: 'browser',
  target: 'chrome120',
  jsx: 'automatic',
  minify: true,
  legalComments: 'none',
  logLevel: 'silent',
  metafile: true,
  absWorkingDir: here,
  define: { 'process.env.NODE_ENV': '"production"' },
  tsconfigRaw: '{}',
})

// License notices for every package that ended up in the bundle (MIT: React, react-dom, scheduler).
const pkgs = new Map()
for (const f of Object.keys(result.metafile.inputs)) {
  const m = f.replaceAll('\\', '/').match(/^(.*\/node_modules\/((?:@[^/]+\/)?[^/]+))\//)
  if (m) pkgs.set(m[2], path.resolve(here, m[1]))
}
const sections = []
for (const name of [...pkgs.keys()].sort()) {
  const dir = await realpath(pkgs.get(name))
  const pj = JSON.parse(await readFile(path.join(dir, 'package.json'), 'utf8'))
  const text = await readFile(path.join(dir, 'LICENSE'), 'utf8')
  sections.push(`${name}@${pj.version} (${pj.license})\n${'-'.repeat(40)}\n${text.trim()}\n`)
}
await writeFile(
  path.join(dist, '.LICENSES.txt'),
  `Third-party code bundled into scene-runtime.js\n\n${sections.join('\n')}`,
)
await build({
  entryPoints: [path.join(here, 'src', 'html-runtime-entry.ts')],
  outfile: path.join(dist, 'scene-html-runtime.js'),
  bundle: true,
  format: 'iife',
  platform: 'browser',
  target: 'chrome120',
  minify: true,
  legalComments: 'none',
  logLevel: 'silent',
  absWorkingDir: here,
  tsconfigRaw: '{}',
})
for (const name of ['effect-runtime', 'effect-host', 'caption-runtime']) {
  await build({
    entryPoints: [path.join(here, 'src', `${name}-entry.ts`)],
    outfile: path.join(dist, `${name}.js`),
    bundle: true,
    format: 'iife',
    platform: 'browser',
    target: 'chrome120',
    minify: true,
    legalComments: 'none',
    logLevel: 'silent',
    absWorkingDir: here,
    tsconfigRaw: '{}',
  })
}

// The checked scene libraries, each one ES module (its licence notices in scene-libs/.LICENSES.txt).
export const SCENE_LIBS = {
  three: "export * from 'three'",
  'lottie-web': "export { default } from 'lottie-web'",
  d3: "export * from 'd3'",
  animejs: "export * from 'animejs'",
  motion: "export * from 'motion'",
}
const libsDir = path.join(dist, 'scene-libs')
await mkdir(libsDir, { recursive: true })
const libPkgs = new Map()
for (const [name, source] of Object.entries(SCENE_LIBS)) {
  const r = await build({
    stdin: { contents: source, resolveDir: here, sourcefile: `${name}-entry.js` },
    outfile: path.join(libsDir, `${name}.js`),
    bundle: true,
    format: 'esm',
    platform: 'browser',
    target: 'chrome120',
    minify: true,
    legalComments: 'none',
    logLevel: 'silent',
    metafile: true,
    absWorkingDir: here,
    define: { 'process.env.NODE_ENV': '"production"' },
  })
  for (const f of Object.keys(r.metafile.inputs)) {
    const m = f.replaceAll('\\', '/').match(/^(.*\/node_modules\/((?:@[^/]+\/)?[^/]+))\//)
    if (m) libPkgs.set(m[2], path.resolve(here, m[1]))
  }
}
const libSections = []
for (const name of [...libPkgs.keys()].sort()) {
  const dir = await realpath(libPkgs.get(name))
  const pj = JSON.parse(await readFile(path.join(dir, 'package.json'), 'utf8'))
  const file = ['LICENSE', 'LICENSE.md', 'LICENSE.txt', 'license', 'LICENCE'].map((f) => path.join(dir, f)).find((f) => existsSync(f))
  const text = file ? await readFile(file, 'utf8') : `${pj.license} (no licence file in the package)`
  libSections.push(`${name}@${pj.version} (${pj.license})\n${'-'.repeat(40)}\n${text.trim()}\n`)
}
await writeFile(path.join(libsDir, '.LICENSES.txt'), `Third-party code bundled into scene-libs/*.js\n\n${libSections.join('\n')}`)

console.log(`scene-runtime.js built (${[...pkgs.keys()].join(', ')})`)
