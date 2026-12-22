// npm for `install_scene_package` (scene_packages.rs runs it with OVS's Node), through npm's own library in place of its
// command: the command would read the project's .npmrc (another registry, a proxy, a shell for scripts) and the
// user's; the library reads no setting but these.
//
//   node -e <this> <npm's folder> look    <name@spec>    <an empty folder>  <cache> <registry>
//   node -e <this> <npm's folder> install <name@version> <the project>      <cache> <registry>
//
// Neither runs a package's scripts. `look` reads metadata only and prints one line of JSON: the version the spec means
// now, who published it, and how many packages come along. The last line on stderr says what went wrong.
const path = require('node:path')

const [npm, mode, spec, dir, cache, registry] = process.argv.slice(-6)
const part = (name) => require(path.join(npm, 'node_modules', name))
const options = {
  registry,
  cache,
  ignoreScripts: true,
  // From npm only, whoever asks: the package, one it brings, the project's package.json or its lock file. For a package
  // from Git npm starts Git, and runs what the package names to build itself, whatever ignoreScripts says.
  allowGit: 'none',
  allowRemote: 'none',
  // A lock file made with a mirror of npm names the mirror: the same packages come from npm.
  replaceRegistryHost: 'always',
  audit: false,
  fund: false,
  savePrefix: '',
  timeout: 60_000,
  retry: { retries: 1 },
}

async function run() {
  const Arborist = part('@npmcli/arborist')
  const tree = new Arborist({ ...options, path: dir })
  if (mode === 'install') {
    await tree.reify({ ...options, add: [spec], save: true })
    return
  }
  const { version, _npmUser } = await part('pacote').manifest(spec, { ...options, fullMetadata: true })
  const name = spec.slice(0, spec.lastIndexOf('@'))
  const ideal = await tree.buildIdealTree({ add: [`${name}@${version}`] })
  const all = [...ideal.inventory.values()].filter((n) => !n.isRoot)
  const other = all.find((n) => n.resolved && !n.resolved.startsWith(registry))
  if (other) throw new Error(notFromNpm(other.name, other.resolved))
  console.log(JSON.stringify({ version, publisher: _npmUser?.name ?? null, along: all.length - 1 }))
}

/** The studio knows this sentence (apps/studio/src/errors.ts) and says it in the user's language. */
const notFromNpm = (name, from) =>
  `the package "${name}" is left out, and nothing was installed: it comes from ${from.replace(/\/\/[^/@]*@/, '//')}, not from npm, and such a package can run programs on this computer while it is installed`

function why(e) {
  if (e.code === 'E404') return `npm has no package ${spec}`
  if (e.code === 'ETARGET') return `npm has no version ${spec}`
  // What `allowGit` and `allowRemote` refuse, as "name@address".
  const refused = /^EALLOW/.test(e.code ?? '') && /^(@?[^@]+)@(.+)$/.exec(e.package ?? '')
  if (!refused) return e.message
  // An older npm takes its own registry's packages for ones from the web (only with a Node of the person's, OVS_NODE).
  if (refused[2].startsWith(registry)) return `the npm of this Node (${require(path.join(npm, 'package.json')).version}) is too old for OVS; without OVS_NODE set, OVS uses its own`
  return notFromNpm(refused[1], refused[2])
}

run().catch((e) => {
  console.error(why(e))
  process.exitCode = 1
})
