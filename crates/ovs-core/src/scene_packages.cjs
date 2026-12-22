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
const options = { registry, cache, ignoreScripts: true, audit: false, fund: false, savePrefix: '', timeout: 60_000, retry: { retries: 1 } }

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
  if (other) throw new Error(`${spec} brings ${other.name} from outside npm (${other.resolved}): OVS does not install it`)
  console.log(JSON.stringify({ version, publisher: _npmUser?.name ?? null, along: all.length - 1 }))
}

run().catch((e) => {
  console.error(e.code === 'E404' ? `npm has no package ${spec}` : e.code === 'ETARGET' ? `npm has no version ${spec}` : e.message)
  process.exitCode = 1
})
