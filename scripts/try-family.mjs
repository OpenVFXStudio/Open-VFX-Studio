// Dev only: runs a model family in the long-lived engine from the command line and prints timings.
//
//   node scripts/try-family.mjs z-image-turbo --prompt "a red fox" --seed 7 [--aspect 1:1] [--repeat 2]
//     [--pick transformer=fp8:gpu,text_encoder=bf16:ramThenGpu] [--file transformer=D:/q4.gguf]
//     [--shared <dir>] [--hub <dir>] [--out <dir>]
//
// The family is the folder given, or `<id>` in the collection beside this repository (`../ovs-model-adapters/models`). Each part runs its `--pick` variant and place (default: its
// first variant on the GPU) from its `--file` (default: the variant's files in the Hugging Face cache, `--hub`,
// default <OVS_HOME or ~/.ovs>/models/hf/hub, at the variant's pinned commit). `--shared` is the folder of the recipe's
// shared files (default: the snapshot of the family's first variant's repository). The engine runs offline with the
// engine Python (<OVS_HOME or ~/.ovs>/engine/env); OVS_ENGINE_VRAM_CAP_GB and OVS_ENGINE_RAM_GB pass through. Each run
// prints its time to the first progress, to the first progress past 0.1 (a step) and its total; the engine's status is printed after the last run.
import { spawn } from 'node:child_process'
import { existsSync, readFileSync } from 'node:fs'
import { homedir, tmpdir } from 'node:os'
import { delimiter, dirname, isAbsolute, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const home = process.env.OVS_HOME || join(homedir(), '.ovs')

function parseArgs(argv) {
  const opts = { pick: {}, file: {}, repeat: 1 }
  const positional = []
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i]
    if (!a.startsWith('--')) {
      positional.push(a)
      continue
    }
    const key = a.slice(2)
    const value = argv[++i]
    if (value === undefined) throw new Error(`${a} needs a value`)
    if (key === 'pick' || key === 'file') {
      for (const item of value.split(',')) {
        const eq = item.indexOf('=')
        if (eq < 1) throw new Error(`--${key} wants part=value, not ${item}`)
        opts[key][item.slice(0, eq)] = item.slice(eq + 1)
      }
    } else if (['family', 'prompt', 'seed', 'aspect', 'repeat', 'shared', 'hub', 'out'].includes(key)) {
      opts[key] = value
    } else {
      throw new Error(`unknown flag ${a}`)
    }
  }
  if (!opts.family) opts.family = positional[0]
  if (!opts.family) throw new Error('name a family: node scripts/try-family.mjs <family id or folder> --prompt "…"')
  if (!opts.prompt) throw new Error('--prompt is required')
  opts.repeat = Math.max(1, Number.parseInt(String(opts.repeat), 10) || 1)
  return opts
}

function snapshot(hub, files) {
  return join(hub, `models--${files.repo.replace('/', '--')}`, 'snapshots', files.revision)
}

function buildRun(opts) {
  const familyDir = isAbsolute(opts.family) || existsSync(opts.family) ? resolve(opts.family) : join(root, '..', 'ovs-model-adapters', 'models', opts.family)
  const family = JSON.parse(readFileSync(join(familyDir, 'family.json'), 'utf8'))
  const hub = opts.hub || join(home, 'models', 'hf', 'hub')
  const parts = family.parts || {}
  const pick = {}
  const files = {}
  for (const [part, info] of Object.entries(parts)) {
    const [variantId, place] = (opts.pick[part] || '').split(':')
    const variant = (info.variants || []).find((v) => v.id === (variantId || info.variants[0].id))
    if (!variant) throw new Error(`${part} has no variant ${variantId}`)
    pick[part] = { variant: variant.id, place: place || 'gpu' }
    files[part] = opts.file[part] || join(snapshot(hub, variant.files), variant.format === 'gguf' ? variant.file : part)
  }
  for (const part of Object.keys(opts.pick)) if (!parts[part]) throw new Error(`the family has no part ${part}`)
  const first = Object.values(parts)[0].variants[0]
  files.shared = opts.shared || snapshot(hub, first.files)
  const inputs = { prompt: opts.prompt }
  if (opts.seed !== undefined) inputs.seed = Number.parseInt(opts.seed, 10)
  if (opts.aspect) inputs.aspect = opts.aspect
  return { familyDir, pick, files, inputs }
}

async function main() {
  const opts = parseArgs(process.argv.slice(2))
  const { familyDir, pick, files, inputs } = buildRun(opts)
  const out = opts.out || join(tmpdir(), 'ovs-try-family')
  const python = process.platform === 'win32' ? join(home, 'engine', 'env', 'Scripts', 'python.exe') : join(home, 'engine', 'env', 'bin', 'python')
  if (!existsSync(python)) throw new Error(`No engine Python at ${python}. Install any model in OVS once, then run this again.`)

  const engineDir = join(root, 'engine')
  const env = {
    ...process.env,
    PYTHONUTF8: '1',
    HF_HUB_OFFLINE: '1',
    PYTHONDONTWRITEBYTECODE: '1',
    PYTHONPATH: [engineDir, process.env.PYTHONPATH].filter(Boolean).join(delimiter),
  }
  console.log(`family ${familyDir}`)
  console.log(`pick ${JSON.stringify(pick)}`)
  console.log(`files ${JSON.stringify(files)}`)
  if (env.OVS_ENGINE_VRAM_CAP_GB) console.log(`OVS_ENGINE_VRAM_CAP_GB=${env.OVS_ENGINE_VRAM_CAP_GB}`)

  const started = Date.now()
  const child = spawn(python, ['-s', '-m', 'ovs_engine', 'engine'], { cwd: engineDir, env, stdio: ['pipe', 'pipe', 'inherit'] })
  const waiters = []
  const exited = new Promise((res) => child.on('exit', (code) => res(code)))
  child.on('exit', (code) => {
    for (const w of waiters.splice(0)) w.reject(new Error(`the engine exited (${code})`))
  })
  createInterface({ input: child.stdout }).on('line', (line) => {
    let msg
    try {
      msg = JSON.parse(line)
    } catch {
      console.log(`[engine] ${line}`)
      return
    }
    for (const w of [...waiters]) {
      if (w.on(msg)) waiters.splice(waiters.indexOf(w), 1)
    }
  })
  const until = (on) => new Promise((res, rej) => waiters.push({ on: (m) => on(m) && (res(m), true), reject: rej }))
  child.stdin.on('error', () => {}) // the engine may be gone already
  const send = (msg) => child.stdin.write(`${JSON.stringify(msg)}\n`)
  const secs = (ms) => `${(ms / 1000).toFixed(1)} s`

  let failed = false
  try {
    await until((m) => m.ready)
    console.log(`ready after ${secs(Date.now() - started)}`)
    for (let i = 1; i <= opts.repeat; i++) {
      const id = `try-${i}`
      const t0 = Date.now()
      let first = null
      let step = null // the first progress past the first tenth: the first denoising step for a family that reports 0.1 before it
      const watch = until((m) => {
        if (m.id !== id) return false
        if (m.progress !== undefined && first === null) first = Date.now() - t0
        if (m.progress > 0.1 && step === null) step = Date.now() - t0
        if (m.message) console.log(`[${secs(Date.now() - t0)}] ${m.message}`)
        return 'result' in m || 'error' in m
      })
      send({ op: 'run', id, family: familyDir, pick, files, inputs, out: join(out, id) })
      const end = await watch
      const total = Date.now() - t0
      if (end.error) {
        failed = true
        console.log(`run ${i}: error: ${end.error}`)
        break
      }
      console.log(`run ${i}: first progress ${first === null ? '-' : secs(first)}, first step ${step === null ? '-' : secs(step)}, total ${secs(total)}`)
      console.log(`run ${i}: result ${JSON.stringify(end.result)} in ${join(out, id)}`)
    }
    const status = until((m) => 'status' in m)
    send({ op: 'status' })
    console.log(`status ${JSON.stringify((await status).status)}`)
  } finally {
    send({ op: 'quit' })
    child.stdin.end()
    const code = await exited
    console.log(`engine exited ${code}`)
  }
  process.exit(failed ? 1 : 0)
}

main().catch((e) => {
  console.error(e.message)
  process.exit(1)
})
