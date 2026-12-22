// Writes the fixed versions and SHA-256 hashes of OVS's Python packages (crates/ovs-core/src/models/locks/*.json):
// PyTorch, what the engine needs, and the packages of every shipped recipe and family, for each system.
//
//   node scripts/lock-python.mjs                      add what a recipe newly names, move nothing
//   node scripts/lock-python.mjs transformers==5.30.0 move that one
//   node scripts/lock-python.mjs --upgrade            the newest of everything (but PyTorch's, moved by name)
//
// It reads package metadata from PyPI and PyTorch's index and downloads no package. Nothing newer than a week is taken
// (a bad release is usually found within days). uv: OVS_UV, else the one OVS installed. After a change, install and run
// the recipes on a real PC before a release: this file only says that the versions agree on paper.
import { spawnSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '..')
const out = path.join(root, 'crates/ovs-core/src/models/locks')
const installRs = fs.readFileSync(path.join(root, 'crates/ovs-core/src/models/install.rs'), 'utf8')
const constant = (name) => new RegExp(`const ${name}: &str = "([^"]+)"`).exec(installRs)[1]
const python = constant('PYTHON_VERSION')
const uv = process.env.OVS_UV ?? path.join(os.homedir(), '.ovs/runtime/uv', process.platform === 'win32' ? 'uv.exe' : 'uv')

const TORCH = 'https://download.pytorch.org/whl'
/** One lock per system PyTorch has wheels for and what its models run on (Windows on ARM and Intel Macs have none);
 * `without`: no wheel exists there. */
const TARGETS = {
  'windows-x86_64-cuda': { platform: 'x86_64-pc-windows-msvc', torch: 'cu128' },
  'windows-x86_64-cpu': { platform: 'x86_64-pc-windows-msvc', torch: 'cpu' },
  'linux-x86_64-cuda': { platform: 'x86_64-unknown-linux-gnu', torch: 'cu128' },
  'linux-x86_64-cpu': { platform: 'x86_64-unknown-linux-gnu', torch: 'cpu' },
  'linux-aarch64-cuda': { platform: 'aarch64-unknown-linux-gnu', torch: 'cu128', without: ['onnxruntime-gpu'] },
  'linux-aarch64-cpu': { platform: 'aarch64-unknown-linux-gnu', torch: 'cpu', without: ['onnxruntime-gpu'] },
  // PyPI's build has MPS.
  'macos-aarch64-mps': { platform: 'aarch64-apple-darwin', without: ['onnxruntime-gpu'] },
}

const pep503 = (n) => n.toLowerCase().replace(/[-_.]+/g, '-')
const nameOf = (req) => pep503(/^[A-Za-z0-9._-]+/.exec(req)[0])

const json = (f) => JSON.parse(fs.readFileSync(f, 'utf8'))
const each = (dir, file) => fs.readdirSync(path.join(root, dir)).map((d) => path.join(root, dir, d, file)).filter(fs.existsSync)
const wanted = [...new Set([
  'torch', 'torchvision', constant('HF_HUB'), constant('PEFT'),
  ...each('recipes', 'recipe.json').flatMap((f) => json(f).python?.packages ?? []),
  ...each('families', 'family.json').flatMap((f) => (json(f).packages ?? []).map((p) => p.name)),
])].sort()

const args = process.argv.slice(2)
const upgrade = args.includes('--upgrade')
const moved = Object.fromEntries(args.filter((a) => a.includes('==')).map((a) => [nameOf(a), a.split('==')[1]]))

const work = fs.mkdtempSync(path.join(os.tmpdir(), 'ovs-lock-'))
// None of this PC's uv settings.
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(UV|PIP)_/i.test(k)))
Object.assign(env, { UV_NO_CONFIG: '1', UV_CACHE_DIR: process.env.OVS_LOCK_CACHE ?? path.join(work, 'cache') })
const weekAgo = new Date(Date.now() - 7 * 86400e3).toISOString().slice(0, 10)

function compile(target, format, input, constraints) {
  const file = path.join(work, format === 'pylock.toml' ? 'pylock.toml' : 'requirements.txt')
  fs.rmSync(file, { force: true })
  const r = spawnSync(uv, [
    'pip', 'compile', input, '--constraint', constraints, '--python-version', python, '--python-platform', target.platform,
    '--only-binary', ':all:', '--no-python-downloads', '--exclude-newer', weekAgo, '--annotation-style', 'line',
    ...(target.torch ? ['--torch-backend', target.torch] : []), '--format', format, '--output-file', file,
  ], { env, encoding: 'utf8' })
  if (r.status !== 0) throw new Error(r.stderr || String(r.error))
  return fs.readFileSync(file, 'utf8')
}

try {
  for (const [name, target] of Object.entries(TARGETS)) {
    const file = path.join(out, `${name}.json`)
    const before = fs.existsSync(file) ? json(file).packages : {}
    const pins = { ...Object.fromEntries(Object.entries(before)
      .filter(([n]) => !upgrade || n === 'torch' || n === 'torchvision')
      .map(([n, p]) => [n, p.version.split('+')[0]])), ...moved }
    const input = path.join(work, 'wanted.in'), constraints = path.join(work, 'pins.txt')
    fs.writeFileSync(input, wanted.filter((w) => !target.without?.includes(nameOf(w))).join('\n') + '\n')
    fs.writeFileSync(constraints, Object.entries(pins).map(([n, v]) => `${n}==${v}`).join('\n') + '\n')

    const packages = {}
    // The wheels this system takes, with their hashes.
    for (const block of compile(target, 'pylock.toml', input, constraints).split('[[packages]]').slice(1)) {
      const wheels = /^wheels = (.*(?:\n .*)*)/m.exec(block)?.[1]
      const p = { version: /^version = "(.+)"/m.exec(block)[1], sha256: [...(wheels ?? '').matchAll(/sha256 = "([0-9a-f]{64})"/g)].map((m) => m[1]), needs: [] }
      if (/^wheels = .*pytorch\.org\//m.test(block)) p.torchIndex = true
      const pkg = pep503(/^name = "(.+)"/m.exec(block)[1])
      if (!p.sha256.length) throw new Error(`${name}: ${pkg} ${p.version} has no wheel with a hash`)
      packages[pkg] = p
    }
    // Which package needs which: uv's `# via` notes, turned round.
    let current
    for (const line of compile(target, 'requirements.txt', input, constraints).split('\n')) {
      const pkg = /^([A-Za-z0-9._-]+)==/.exec(line)
      if (pkg) current = pep503(pkg[1])
      const via = /# via (.+)$/.exec(line)
      for (const by of via?.[1].split(',') ?? []) {
        const n = by.trim()
        if (!n.startsWith('-')) packages[nameOf(n)].needs.push(current)
      }
    }
    const rows = Object.keys(packages).sort().map((n) => `    ${JSON.stringify(n)}: ${JSON.stringify(packages[n])}`)
    const index = target.torch ? `${TORCH}/${target.torch}` : 'https://pypi.org/simple'
    fs.writeFileSync(file, `{\n  "python": ${JSON.stringify(python)},\n  "torchIndex": ${JSON.stringify(index)},\n  "packages": {\n${rows.join(',\n')}\n  }\n}\n`)
    const changed = Object.keys(packages).filter((n) => before[n]?.version !== packages[n].version)
    console.log(`${name}: ${rows.length} packages${changed.length ? `, changed: ${changed.map((n) => `${n} ${packages[n].version}`).join(', ')}` : ''}`)
  }
} finally {
  fs.rmSync(work, { recursive: true, force: true })
}
