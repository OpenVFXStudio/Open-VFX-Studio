// The public model collection (its own repository, `ovs-models`; spec: Open-VFX-Studio-dev
// specs/2026-12-23-model-connections-design.md): one folder a model, `models/<id>/`.
//
//   node scripts/collection.mjs check <folder>          every entry is complete and honest
//   node scripts/collection.mjs pages <folder>          writes the front pages, one a job and one a model from the entries
//   node scripts/collection.mjs sizes <folder> <id>     writes the size of each package into the entry's lists (asks PyPI)
//   node scripts/collection.mjs tried <folder> <id> <build> <record.json>
//       writes a run into the entry and its page; <build>/<version> where the weights come in several. The record: {"date", "system", "card", "driver", "work", "seconds"},
//       and what the run showed of the build: "limits", "vramGb", "note". One that does not run: {"why": "..."}.
//   node scripts/collection.mjs release <folder> --key <file>
//       all of it for a release, on the maintainer's PC: checks, writes the pages, signs the list, checks its own result
//       with the app's public key, and says what to commit.
//   node scripts/collection.mjs verify <folder>         what the collection's workflow runs: entries, pages, list, signature
import { execFileSync } from 'node:child_process'
import { createPublicKey, verify } from 'node:crypto'
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { pages } from './collection-pages.mjs'
import { lacking } from './ffmpeg-names.mjs'
import { buildIndex, entryFiles, indexBytes, inRepository, publicHex, signBytes, usedBy } from './registry-sign.mjs'

/** What models run on, by PyTorch's names: NVIDIA, AMD, Intel, Apple, and no card. A build is one of these, or one on one
 *  system (`linux-rocm`). The same as RUNS_ON in models/builds.rs. */
export const RUNS_ON = ['cuda', 'rocm', 'xpu', 'mps', 'cpu']
const SYSTEMS = ['windows', 'linux', 'macos']
/** `linux-rocm` → `['linux', 'rocm']`, `rocm` → `['', 'rocm']`, `linux` → `['linux', '']`. */
const parts = (key) => {
  const [a, b] = key.includes('-') ? [key.slice(0, key.indexOf('-')), key.slice(key.indexOf('-') + 1)] : SYSTEMS.includes(key) ? [key, ''] : ['', key]
  return [a, b]
}
/** The jobs of OVS a model can do and the version of each contract: the same table as JOBS in models/builds.rs. */
export const JOBS = { 'clean-sound': 1, 'track-points': 1, 'remove-object': 1, 'cut-out': 1, 'upscale-video': 1, 'frames-between': 1 }

const RECIPE = ['id', 'name', 'kind', 'capabilities', 'summary', 'summaryKo', 'guide', 'license', 'licenseName', 'commercial', 'reviewed', 'shipped', 'vramGb', 'diskGb', 'platforms', 'python', 'files', 'releases', 'inputs', 'output', 'family', 'runner', 'repo', 'revision', 'remoteCode', 'keepLoaded', 'needsOvs', 'job', 'builds', 'news']
const REQUIRED = ['id', 'name', 'kind', 'capabilities', 'summary', 'summaryKo', 'guide', 'license', 'commercial', 'vramGb', 'diskGb', 'python', 'files', 'inputs', 'output', 'needsOvs', 'builds']
const BUILD = ['state', 'tried', 'why', 'limits', 'files', 'python', 'adapter', 'vramGb', 'diskGb', 'settings', 'versions']
/** The weights of a build in one size, the best first: the same as Version in models/builds.rs. */
const VERSION = ['id', 'vramGb', 'diskGb', 'files', 'tried', 'limits', 'settings']
const TRIED = ['date', 'system', 'card', 'driver', 'work', 'seconds', 'note']
/** A line on what a version changed: OVS says it to who has the version before. The same as News in models/builds.rs. */
const NEWS = ['date', 'text', 'textKo']
const FILES = ['repo', 'revision', 'allow', 'gated', 'sha256']
const RELEASE = ['url', 'size', 'sha256']
/** The same rule as models/release.rs: a file of a GitHub release, and nothing that could be read as another host or path. */
const RELEASED = /^https:\/\/github\.com\/(?:[A-Za-z0-9_+-](?:[A-Za-z0-9_+.-]*[A-Za-z0-9_+-])?\/){2}releases\/download\/[A-Za-z0-9_+-](?:[A-Za-z0-9_+.-]*[A-Za-z0-9_+-])?\/([A-Za-z0-9_+-](?:[A-Za-z0-9_+.-]*[A-Za-z0-9_+-])?)$/
const released = (r) => (r.releases ?? []).map((f) => String(f.url).match(RELEASED)?.[1]).filter(Boolean)
const PYTHON = ['torch', 'packages', 'lock']
/** `family.json`, the same as Family, Part and Variant in models/family.rs. */
const FAMILY = ['id', 'name', 'parts', 'packages', 'addons', 'rules']
const PART = ['role', 'precision', 'variants']
const VARIANT = ['id', 'precision', 'format', 'files', 'file', 'vramGb', 'diskGb']
const ROLES = ['encoder', 'denoiser', 'decoder', 'other']
const PART_PRECISIONS = ['fp32', 'bf16', 'fp16']
const PRECISIONS = ['bf16', 'fp16', 'fp8', 'q8', 'q6', 'q5', 'q4']
const FORMATS = ['diffusers', 'safetensors', 'gguf']
const LOCKS = path.join(path.dirname(fileURLToPath(import.meta.url)), '../crates/ovs-core/src/models/locks')
/** In a list of packages, after each: the bytes of its largest wheel. */
const SIZE = /^\s*# size [1-9][0-9]*\s*$/
const PICKLES = /\.(bin|pt|pth|ckpt|pkl|pickle|joblib)$/i
/** Python that unpickles, or that would hide it. */
const UNPICKLES = /\b(pickle|cPickle|joblib|dill|cloudpickle|builtins)\b|allow_pickle\s*=\s*True|torch\.jit\.load|(?<![.\w])(eval|exec|__import__)\s*\(/

const json = (file) => JSON.parse(readFileSync(file, 'utf8'))
const text = (v) => typeof v === 'string' && v.trim() !== ''
const plain = (name) => name.toLowerCase().replace(/[-_.]+/g, '-')

/** Every `torch.load(` of Python source with what is between its brackets. */
function torchLoads(source) {
  const found = []
  for (const m of source.matchAll(/\btorch\.load\s*\(/g)) {
    let depth = 1
    let at = m.index + m[0].length
    const from = at
    for (; at < source.length && depth; at++) depth += source[at] === '(' ? 1 : source[at] === ')' ? -1 : 0
    found.push(source.slice(from, at))
  }
  return found
}

/** The latest day that has begun anywhere on earth: a record holds the day of the PC it was run on. */
const latestDay = () => new Date(Date.now() + 14 * 3600e3).toISOString().slice(0, 10)

/** What is wrong with the entry in `dir`, one sentence each. */
export function checkEntry(dir, today = latestDay()) {
  const wrong = []
  const say = (what) => wrong.push(what)
  const unknown = (what, o, known) => {
    for (const k of Object.keys(o ?? {})) if (!known.includes(k)) say(`${what} has a field nobody reads: ${k}`)
  }
  let r
  try {
    r = json(path.join(dir, 'recipe.json'))
  } catch (e) {
    return [`recipe.json does not read: ${e.message}`]
  }
  const names = readdirSync(dir)
  const allowed = [...entryFiles(dir), 'README.md']
  for (const f of names) if (!allowed.includes(f)) say(`${f} does not belong in an entry (weights stay with their makers)`)
  for (const f of entryFiles(dir)) if (readFileSync(path.join(dir, f)).includes(13)) say(`${f} has Windows line ends: its hash would differ online`)
  for (const f of ['LICENSE', 'NOTICE']) {
    if (!names.includes(f)) continue
    const bytes = readFileSync(path.join(dir, f))
    if (bytes.length > 64 * 1024) say(`${f} is longer than 64 KB`)
    // Control characters, or bytes that are no UTF-8 (U+FFFD).
    else if (/[\0-\x08\x0e-\x1f\ufffd]/.test(bytes.toString('utf8'))) say(`${f} is not plain text`)
    else if (!bytes.toString('utf8').trim()) say(`${f} is empty`)
  }

  unknown('recipe.json', r, RECIPE)
  if (r.id !== path.basename(path.resolve(dir))) say('its id is not the name of its folder')
  if (!/^[a-z0-9][a-z0-9-]{1,62}$/.test(r.id ?? '')) say('an id is small letters, digits and dashes')
  for (const k of REQUIRED) if (r[k] === undefined || r[k] === '') say(`${k} is missing`)
  if (!/^\d+\.\d+\.\d+$/.test(r.needsOvs ?? '')) say('needsOvs is the oldest version of OVS that runs it, like 0.2.0')
  if (r.job) {
    if (JOBS[r.job.id] !== r.job.contract) say(`OVS has no job ${r.job.id} by contract ${r.job.contract}`)
    if (!r.capabilities?.includes(r.job.id)) say(`capabilities does not name its job, ${r.job.id}`)
  }
  if (r.news !== undefined && !(Array.isArray(r.news) && r.news.length)) say('news is a list of what its versions changed, the newest first')
  ;(Array.isArray(r.news) ? r.news : []).forEach((n, i) => {
    unknown('news', n, NEWS)
    if (!/^\d{4}-\d\d-\d\d$/.test(n.date ?? '') || n.date > today) say('news: the day it came out, like 2026-12-30')
    if (i && n.date > r.news[i - 1].date) say('news: the newest comes first')
    for (const k of ['text', 'textKo']) if (typeof n[k] !== 'string' || !n[k].trim() || n[k].length > 160) say(`news: ${k} is one line for who uses it, at most 160 characters`)
  })
  if (r.remoteCode) say('it runs Python out of its download (remoteCode); the collection holds only adapters we wrote')
  const own = !r.runner && !r.family

  const files = (what, list) => {
    for (const f of list ?? []) {
      unknown(`${what} of ${f.repo}`, f, FILES)
      if (!/^[0-9a-f]{40}$/.test(f.revision ?? '')) say(`${what}: ${f.repo} is not pinned to a commit`)
      if (!f.allow?.length) say(`${what}: ${f.repo} does not say which files it needs`)
      for (const name of f.allow ?? []) {
        if (/[*?[\]]/.test(name)) say(`${what}: ${name} is a pattern; name each file`)
        else if (!/^[0-9a-f]{64}$/.test(f.sha256?.[name] ?? '')) say(`${what}: ${name} has no SHA-256`)
      }
      for (const name of Object.keys(f.sha256 ?? {})) if (!f.allow?.includes(name)) say(`${what}: a SHA-256 for ${name}, which it does not fetch`)
    }
  }
  const adapter = (what, name, list) => {
    // One a runner runs may bring its model's network in an adapter.
    if (!own && !entryFiles(dir).includes(name)) return
    if (!entryFiles(dir).includes(name)) return say(`${what}: ${name} is missing`)
    code(what, name, list, (source) => {
      // A model run once gets a report with these two only; a stopped run ends at the next of them.
      const asked = source.match(/\breport\.(?!progress\b|message\b)\w+/)
      if (asked) say(`${what}: ${name} uses ${asked[0]}; an adapter has report.progress and report.message`)
    })
  }
  /** Python that runs on somebody's PC: what it opens and what it asks for. */
  const code = (what, name, list, more) => {
    const source = readFileSync(path.join(dir, name), 'utf8').replace(/^\s*#.*$/gm, '')
    const loads = torchLoads(source)
    if (loads.some((l) => !/weights_only\s*=\s*True/.test(l))) say(`${what}: ${name} has a torch.load without weights_only=True`)
    if (UNPICKLES.test(source)) say(`${what}: ${name} uses ${source.match(UNPICKLES)[0].trim()}, which can run code out of a file`)
    more(source)
    for (const l of lacking(source)) say(`${what}: ${name} asks ffmpeg for something OVS's own does not have: ${l}`)
    const pickles = [...(list ?? []).flatMap((f) => f.allow ?? []), ...released(r)].filter((n) => PICKLES.test(n))
    // util.torchscript_weights reads only the numbers of a TorchScript file.
    const read = loads.length || /\btorchscript_weights\s*\(/.test(source)
    if (pickles.length && !read) say(`${what}: ${pickles[0]} can hold code; ${name} must open it with torch.load(..., weights_only=True)`)
  }
  const python = (what, p) => {
    unknown(`${what} python`, p, PYTHON)
    if (!own) return
    if (!p?.lock) return p?.packages?.length ? say(`${what}: python.lock is missing (each package with its hash)`) : undefined
    if (!entryFiles(dir).includes(p.lock)) return say(`${what}: ${p.lock} is missing`)
    const lines = readFileSync(path.join(dir, p.lock), 'utf8').replace(/\\\n/g, ' ').split('\n')
    const has = [], sized = new Set()
    for (const whole of lines) {
      // The size of the package above (`sizes` writes it): what an install fetches is shown from these.
      if (SIZE.test(whole)) sized.add(has.at(-1))
      const line = whole.replace(/(^| )#.*/, '').trim()
      if (!line) continue
      const m = line.match(/^([A-Za-z0-9._-]+)==[A-Za-z0-9.+!_]+( ?;[^-]*(?:-(?!-)[^-]*)*)?( +--hash=sha256:[0-9a-f]{64})+$/)
      if (!m) say(`${p.lock}: this line is not name==version with its hashes: ${line.slice(0, 60)}`)
      else has.push(plain(m[1]))
    }
    const unsized = has.filter((n) => !sized.has(n))
    if (unsized.length) say(`${p.lock} does not say the size of ${unsized[0]}: node scripts/collection.mjs sizes <folder> ${r.id}`)
    for (const want of p.packages ?? []) {
      const name = plain(want.match(/^[A-Za-z0-9._-]+/)?.[0] ?? '')
      if (!has.includes(name)) say(`${p.lock} does not have ${want}`)
    }
    if (p.torch && has.some((n) => n === 'torch' || n === 'torchvision')) say(`${p.lock} names torch, which comes from OVS`)
  }

  for (const f of r.releases ?? []) {
    unknown('a file of a release', f, RELEASE)
    if (!RELEASED.test(f.url ?? '')) say(`releases: ${f.url} is not https://github.com/<owner>/<repo>/releases/download/<tag>/<name>`)
    if (!/^[0-9a-f]{64}$/.test(f.sha256 ?? '')) say(`releases: ${f.url} has no SHA-256`)
    if (!(Number.isInteger(f.size) && f.size > 0)) say(`releases: ${f.url} does not say its size in bytes`)
  }
  if (new Set(released(r)).size !== released(r).length) say('releases: two files have the same name')
  const inVersions = Object.values(r.builds ?? {}).some((b) => b.versions)
  if (r.builds && !r.files?.length && !r.releases?.length && !inVersions) say('it names no file of a model')

  const records = (of, system, tried) => {
    for (const t of tried ?? []) {
      unknown(`a record of ${of}`, t, TRIED)
      if (!/^\d{4}-\d\d-\d\d$/.test(t.date ?? '') || Number.isNaN(Date.parse(t.date)) || t.date > today) say(`a record of ${of} has no real date`)
      if (!SYSTEMS.includes(t.system) || (system && t.system !== system)) say(`a record of ${of} is not from ${system || SYSTEMS.join(', ')}`)
      for (const k of ['card', 'work']) if (!text(t[k])) say(`a record of ${of} does not say its ${k}`)
      if (!text(t.note) && (!text(t.driver) || !(t.seconds > 0))) say(`a record of ${of} has no driver or seconds, and no note why`)
    }
  }
  const versions = (key, system, b) => {
    if (b.versions.length < 2) say(`the ${key} build: one version is no choice`)
    if (b.tried || b.files) say(`the ${key} build: files and records belong to its versions`)
    b.versions.forEach((v, i) => {
      unknown(`version ${v.id} of ${key}`, v, VERSION)
      if (!/^[A-Za-z0-9][A-Za-z0-9.-]{0,23}$/.test(v.id ?? '')) say(`the ${key} build: a version's id is a short name like 2-bit`)
      if (b.versions.findIndex((o) => o.id === v.id) !== i) say(`the ${key} build: two versions are called ${v.id}`)
      for (const k of ['vramGb', 'diskGb']) if (!(v[k] > 0)) say(`the ${key} build: ${v.id} does not say its ${k}`)
      const before = b.versions[i - 1]
      if (before && v.vramGb >= before.vramGb) say(`the ${key} build: ${v.id} needs more memory than ${before.id} before it; the best comes first`)
      if (!v.files?.length) say(`the ${key} build: ${v.id} names no file`)
      files(`version ${v.id} of ${key}`, v.files)
      records(`${key}/${v.id}`, system, v.tried)
    })
  }

  /** A model of several parts, which OVS's engine runs: the sizes of each, and the code that puts them together. */
  const family = (id) => {
    if (id !== r.id) return say(`its family is its own, called ${r.id}`)
    // An older OVS that is not told to pass over the entry refuses the whole list for its files.
    const [major, minor, patch] = String(r.needsOvs).split('.').map(Number)
    if (major * 1e6 + minor * 1e3 + patch < 2002) say('a family needs OVS 0.2.2 or newer: needsOvs')
    const missing = ['family.json', 'family.py'].filter((f) => !names.includes(f))
    for (const f of missing) say(`${f} is missing`)
    if (missing.length) return
    let f
    try {
      f = json(path.join(dir, 'family.json'))
    } catch (e) {
      return say(`family.json does not read: ${e.message}`)
    }
    unknown('family.json', f, FAMILY)
    if (f.id !== r.id) say(`family.json is of ${f.id}`)
    const parts = Object.entries(f.parts ?? {})
    if (!parts.length) say('family.json has no parts')
    for (const [name, p] of parts) {
      unknown(`the part ${name}`, p, PART)
      if (!ROLES.includes(p.role)) say(`the part ${name}: ${p.role} is no role`)
      if (p.precision && !PART_PRECISIONS.includes(p.precision)) say(`the part ${name}: ${p.precision} is no precision`)
      if (!p.variants?.length) say(`the part ${name} comes in no size`)
      for (const v of p.variants ?? []) {
        const what = `${name}/${v.id}`
        unknown(what, v, VARIANT)
        if (!PRECISIONS.includes(v.precision)) say(`${what}: ${v.precision} is no precision`)
        if (!FORMATS.includes(v.format)) say(`${what}: ${v.format} is no format`)
        for (const k of ['vramGb', 'diskGb']) if (!(v[k] > 0)) say(`${what} does not say its ${k}`)
        if (!v.files?.allow?.length) say(`${what} names no file`)
        files(what, v.files ? [v.files] : [])
        if (v.format === 'gguf' && !v.file) say(`${what} does not say which file it loads`)
        if (v.file && !v.files?.allow?.includes(v.file)) say(`${what} loads ${v.file}, which it does not fetch`)
      }
    }
    // It runs in OVS's own engine: nothing is installed there that OVS does not bring itself.
    const locks = readdirSync(LOCKS).map((l) => json(path.join(LOCKS, l)).packages)
    for (const want of [...(r.python?.packages ?? []), ...(f.packages ?? []).map((p) => p.name)]) {
      const name = plain(want.match(/^[A-Za-z0-9._-]+/)?.[0] ?? '')
      if (!locks.every((l) => l[name])) say(`${want} is not in OVS's own packages, and a family can bring none`)
    }
    const all = parts.flatMap(([, p]) => p.variants ?? []).map((v) => v.files)
    code('its family', 'family.py', [...(r.files ?? []), ...all].filter(Boolean), (source) => {
      for (const d of ['build', 'run']) if (!new RegExp(`^(def ${d}\\(|.*\\b${d}\\b.*=)`, 'm').test(source)) say(`family.py does not define ${d}`)
    })
  }

  const builds = r.builds ?? {}
  if (r.family) family(r.family)
  else for (const f of ['family.json', 'family.py']) if (names.includes(f)) say(`${f} is there and the recipe names no family`)
  for (const on of RUNS_ON) if (!Object.keys(builds).some((k) => parts(k)[1] === on)) say(`it says nothing of ${on}`)
  for (const [key, b] of Object.entries(builds)) {
    const [system, on] = parts(key)
    if (!RUNS_ON.includes(on) || (system && !SYSTEMS.includes(system))) say(`builds: ${key} is no kind of PC`)
    unknown(`the ${key} build`, b, BUILD)
    if (b.state === 'does-not-run') {
      if (!text(b.why)) say(`the ${key} build does not say why it does not run`)
      continue
    }
    if (r.family) for (const k of ['adapter', 'python', 'files', 'versions']) if (b[k]) say(`the ${key} build: a family has no ${k} of its own for a card; its parts have the sizes`)
    if (b.versions) versions(key, system, b)
    const tried = [...(b.tried ?? []), ...(b.versions ?? []).flatMap((v) => v.tried ?? [])]
    if (b.state === 'tried' && !tried.length) say(`the ${key} build says tried and has no record of it`)
    if (b.state !== 'tried' && tried.length) say(`the ${key} build has a record and does not say tried`)
    if (!['tried', 'not-tried'].includes(b.state)) say(`the ${key} build has no state (tried, not-tried or does-not-run)`)
    records(key, system, b.tried)
    if (b.files) files(`the ${key} build`, b.files)
    if (b.python) python(`the ${key} build`, b.python)
    if (!r.family) adapter(`the ${key} build`, b.adapter ?? 'adapter.py', b.versions?.flatMap((v) => v.files ?? []) ?? b.files ?? r.files)
  }
  // A file says in its name who it is for: `adapter-cuda.py`, `adapter-linux-rocm.py`, `lock-windows.txt`.
  const used = usedBy(r, names)
  for (const name of entryFiles(dir)) {
    const [, stem, who, ext] = name.match(/^(adapter|lock)(?:-(.+))?(\.\w+)$/) ?? []
    if (!stem) continue
    const by = used[name] ?? []
    if (!by.length) say(`no build uses ${name}`)
    else if (who) {
      const [system, on] = parts(who)
      const other = by.find((k) => (system && parts(k)[0] !== system) || (on && parts(k)[1] !== on))
      if (other) say(`${name} is used by ${other}, which its name does not say`)
    } else if (new Set(by.map((k) => parts(k)[1])).size === 1) {
      const only = by.length === 1 ? by[0] : parts(by[0])[1]
      say(`only ${only} uses ${name}: call it ${stem}-${only}${ext}`)
    }
  }
  files('files', r.files)
  python('files', r.python)
  if (!own && !entryFiles(dir).some((f) => f.startsWith('adapter')) && [...(r.files ?? []).flatMap((f) => f.allow ?? []), ...released(r)].some((n) => PICKLES.test(n)))
    say('it fetches a file that can hold code, which its runner does not read by weights only')
  return [...new Set(wrong)]
}

export const ids = (root) =>
  readdirSync(path.join(root, 'models'), { withFileTypes: true })
    .filter((d) => d.isDirectory())
    .map((d) => d.name)
    .sort()

/** Entries taken back: `[{id, why, date}]`, all of them ever. */
export function withdrawn(root) {
  const file = path.join(root, 'withdrawn.json')
  return existsSync(file) ? json(file) : []
}

/** What is wrong in the whole collection: `{<id or file>: [sentences]}`. */
export function checkAll(root, today) {
  const wrong = {}
  for (const id of ids(root)) {
    const w = checkEntry(path.join(root, 'models', id), today)
    if (w.length) wrong[id] = w
  }
  const gone = withdrawn(root).flatMap((w) => [
    ...(text(w.id) && text(w.why) && /^\d{4}-\d\d-\d\d$/.test(w.date ?? '') ? [] : [`${w.id}: it needs id, why and date`]),
    ...(existsSync(path.join(root, 'models', String(w.id))) ? [`${w.id} is withdrawn and still in models/`] : []),
  ])
  if (gone.length) wrong['withdrawn.json'] = gone
  return wrong
}

const lf = (s) => s.replace(/\r\n/g, '\n')

/** What was written by hand into a page that is made: it stays where it is, before the first heading below the title. */
const NOTICE = /<!-- notice -->[\s\S]*?<!-- \/notice -->\n/

/** Writes the pages, and removes those of a job that has no model any more; returns the paths that changed. With `look`,
 *  only says which would. */
export function writePages(root, look = false) {
  const all = ids(root).map((id) => {
    const dir = path.join(root, 'models', id)
    const parts = existsSync(path.join(dir, 'family.json')) ? { parts: json(path.join(dir, 'family.json')).parts } : {}
    return { ...json(path.join(dir, 'recipe.json')), ...parts }
  })
  const changed = []
  const made = pages(all, withdrawn(root))
  for (const [name, page] of Object.entries(made)) {
    const file = path.join(root, name)
    const now = existsSync(file) ? lf(readFileSync(file, 'utf8')) : undefined
    const [notice] = now?.match(NOTICE) ?? []
    const body = notice ? page.replace('\n## ', () => `\n${notice}\n## `) : page
    if (now === body) continue
    changed.push(name)
    if (look) continue
    mkdirSync(path.dirname(file), { recursive: true })
    writeFileSync(file, body)
  }
  const jobs = path.join(root, 'jobs')
  for (const f of existsSync(jobs) ? readdirSync(jobs).filter((f) => f.endsWith('.md')) : []) {
    if (made[`jobs/${f}`]) continue
    changed.push(`jobs/${f}`)
    if (!look) rmSync(path.join(jobs, f))
  }
  return changed
}

/** Writes the record of a run into build `key` of entry `id`, and its pages. Returns what is wrong with it, if anything
 * (then nothing is written). */
export function addRecord(root, id, key, record) {
  const file = path.join(root, 'models', id, 'recipe.json')
  if (!existsSync(file)) return [`there is no entry ${id}`]
  const before = readFileSync(file)
  const r = json(file)
  const [build, version] = key.split('/')
  const b = r.builds?.[build]
  if (!b) return [`${id} has no build ${build} (it has ${Object.keys(r.builds ?? {}).join(', ')})`]
  const names = b.versions?.map((v) => `${build}/${v.id}`)
  // A run is of one size; that none of them runs is of the build.
  const of = b.versions && !(record.why && !version) ? b.versions.find((v) => v.id === version) : b
  if (version && !of) return [`${id} has no version ${version} for ${build}${names ? ` (it has ${names.join(', ')})` : ''}`]
  if (!of || (version && !names)) return [names ? `say which version ran: ${names.join(', ')}` : `${id} comes in one version for ${build}`]
  if (version && record.why) return [`a version that does not run is not in the entry: take ${version} out`]
  const { limits, vramGb, why, ...run } = record
  if (why) {
    b.state = 'does-not-run'
    b.why = why
    delete b.tried
    delete b.versions
  } else {
    b.state = 'tried'
    of.tried = [...(of.tried ?? []), run]
    delete b.why
  }
  if (limits !== undefined) of.limits = limits
  if (vramGb !== undefined) of.vramGb = vramGb
  writeFileSync(file, JSON.stringify(r, null, 2) + '\n')
  const wrong = checkEntry(path.dirname(file))
  if (wrong.length) writeFileSync(file, before)
  else writePages(root)
  return wrong
}

/** `text` (a list of packages with their hashes) with the size of each after it. `ask`: PyPI's words about one version. */
export async function sizedLock(text, ask = askPyPI) {
  const nl = text.includes('\r\n') ? '\r\n' : '\n'
  const lines = text.split(/\r?\n/).filter((l) => !SIZE.test(l))
  const out = []
  let block = []
  for (const line of lines) {
    out.push(line)
    if (!line.trim() || line.trim().startsWith('#')) continue
    block.push(line)
    if (line.trimEnd().endsWith('\\')) continue
    const what = block.join(' ')
    block = []
    const [, name, version] = what.match(/^([A-Za-z0-9._-]+)==([A-Za-z0-9.+!_]+)/) ?? []
    if (!name) throw new Error(`This line is not name==version: ${what.slice(0, 60)}`)
    const hashes = [...what.matchAll(/--hash=sha256:([0-9a-f]{64})/g)].map((m) => m[1])
    const size = Math.max(0, ...(await ask(name, version)).filter((u) => u.packagetype === 'bdist_wheel' && hashes.includes(u.digests.sha256)).map((u) => u.size))
    if (!size) throw new Error(`PyPI has no wheel of ${name} ${version} with one of these hashes.`)
    out.push(`    # size ${size}`)
  }
  return out.join(nl)
}

async function askPyPI(name, version) {
  const r = await fetch(`https://pypi.org/pypi/${name}/${version}/json`)
  if (!r.ok) throw new Error(`PyPI does not know ${name} ${version} (${r.status}).`)
  return (await r.json()).urls
}

/** Writes the sizes into the lists of entry `id`. */
async function writeSizes(root, id) {
  const dir = path.join(root, 'models', id)
  const r = json(path.join(dir, 'recipe.json'))
  const lists = [...new Set([r.python, ...Object.values(r.builds ?? {}).map((b) => b.python)].map((p) => p?.lock).filter(Boolean))]
  for (const l of lists) writeFileSync(path.join(dir, l), await sizedLock(readFileSync(path.join(dir, l), 'utf8')))
  return lists
}

/** The app's public key (hex), read from its source. */
export function appKey() {
  const rs = readFileSync(path.join(path.dirname(fileURLToPath(import.meta.url)), '../crates/ovs-core/src/models/registry.rs'), 'utf8')
  const body = rs.match(/REGISTRY_PUBLIC_KEY: \[u8; 32\] = \[([^\]]+)\]/)[1]
  return [...body.matchAll(/0x([0-9a-f]{2})/g)].map((m) => m[1]).join('')
}

const fits = (bytes, sig, hex) =>
  /^[0-9a-f]{128}$/.test(sig) &&
  verify(null, bytes, createPublicKey({ key: Buffer.from(`302a300506032b6570032100${hex}`, 'hex'), format: 'der', type: 'spki' }), Buffer.from(sig, 'hex'))

const listed = (root, generated) => ({ ...buildIndex(path.join(root, 'models'), generated), withdrawn: withdrawn(root) })

/** Why the signed list in `root` is not the one of its entries (or not signed for `hex`); empty when it is. */
export function verifyList(root, hex = appKey()) {
  const [file, sigFile] = ['index.json', 'index.json.sig'].map((f) => path.join(root, 'models', f))
  if (!existsSync(file) || !existsSync(sigFile)) return ['the list is not signed yet']
  const bytes = readFileSync(file)
  if (!fits(bytes, readFileSync(sigFile, 'utf8').trim(), hex)) return ["the list's signature does not fit the app's public key"]
  const has = JSON.parse(bytes)
  return JSON.stringify(has) === JSON.stringify(listed(root, has.generated)) ? [] : ['an entry changed since the list was signed']
}

/** The entries whose code or packages are others than in the signed list and that do not say what changed (`news`): who has
 *  the version before is asked to update, and is to know what for. */
function unsaid(root) {
  const file = path.join(root, 'models', 'index.json')
  if (!existsSync(file)) return []
  const before = new Map((json(file).recipes ?? []).map((e) => [e.id, e]))
  const code = (e) => JSON.stringify(e.files.filter((f) => !['recipe.json', 'LICENSE', 'NOTICE'].includes(f.path)))
  const news = (e) => JSON.stringify(e.card?.news ?? [])
  return listed(root, '').recipes.filter((e) => before.has(e.id) && code(before.get(e.id)) !== code(e) && news(before.get(e.id)) === news(e)).map((e) => e.id)
}

/** Checks, writes and signs everything. Returns `{changed, generated}` or throws one plain sentence. */
export function release(root, keyFile, { hex = appKey(), now = new Date() } = {}) {
  if (!keyFile) throw new Error('Say where your key is: --key <file>.')
  // Never named in what is said here: this output may be pasted somewhere.
  if (!existsSync(keyFile) || !statSync(keyFile).isFile()) throw new Error('There is no key file at the place you gave. Nothing was changed.')
  if (inRepository(keyFile)) throw new Error('The key file is inside a git repository, where it could be published. Move it out first. Nothing was changed.')
  const pem = readFileSync(keyFile, 'utf8')
  let mine
  try {
    mine = publicHex(pem)
  } catch {
    throw new Error('The file you gave is not a key. Nothing was changed.')
  }
  if (mine !== hex) throw new Error('This key is not the one the app trusts, so OVS would refuse the list. Nothing was changed.')
  const wrong = checkAll(root)
  if (Object.keys(wrong).length) throw new Error(`The entries are not ready. Nothing was changed.\n${told(wrong)}`)
  const silent = unsaid(root)
  if (silent.length) throw new Error(`Say in "news" of recipe.json what changed for who uses it: ${silent.join(', ')}. Nothing was changed.`)
  const changed = writePages(root)
  const file = path.join(root, 'models', 'index.json')
  if (verifyList(root, hex).length) {
    const last = existsSync(file) ? json(file).generated : ''
    const generated = now.toISOString()
    if (generated <= last) throw new Error(`The list here is from ${last}, later than this PC's clock. Set the clock, or OVS would refuse the new list as an old one.`)
    const bytes = indexBytes(listed(root, generated))
    writeFileSync(file, bytes)
    writeFileSync(`${file}.sig`, signBytes(bytes, pem) + '\n')
    changed.push('models/index.json', 'models/index.json.sig')
  }
  const after = [...verifyList(root, hex), ...writePages(root, true).map((p) => `${p} is stale`)]
  if (after.length) throw new Error(`The result does not check out, so do not publish it: ${after.join('; ')}.`)
  return { changed, generated: json(file).generated }
}

const told = (wrong) =>
  Object.entries(wrong)
    .map(([id, w]) => `${id}\n${w.map((s) => `  - ${s}`).join('\n')}`)
    .join('\n')

async function main([what, root, ...rest]) {
  const known = ['check', 'pages', 'sizes', 'tried', 'release', 'verify']
  if (!known.includes(what) || !root || !existsSync(path.join(root, 'models'))) throw new Error(`usage: node scripts/collection.mjs ${known.join('|')} <the collection's folder>`)
  if (what === 'pages') {
    const changed = writePages(root)
    return console.log(changed.length ? `Written: ${changed.join(', ')}` : 'The pages are up to date.')
  }
  if (what === 'sizes') {
    if (!rest[0]) throw new Error('usage: sizes <folder> <id>')
    const lists = await writeSizes(root, rest[0])
    return console.log(lists.length ? `Written: ${lists.join(', ')}` : `${rest[0]} has no list of packages.`)
  }
  if (what === 'tried') {
    const [id, key, record] = rest
    if (!record) throw new Error('usage: tried <folder> <id> <build> <record.json>')
    const wrong = addRecord(root, id, key, json(record))
    if (wrong.length) throw new Error(`Nothing was written.\n${told({ [id]: wrong })}`)
    return console.log(`Written into ${id}, and the pages. It reaches people with the next release.`)
  }
  if (what === 'release') {
    const at = rest.indexOf('--key')
    const { changed, generated } = release(root, at < 0 ? undefined : rest[at + 1])
    let status = ''
    try {
      status = execFileSync('git', ['-C', root, 'status', '--short'], { encoding: 'utf8', windowsHide: true })
    } catch {
      // Not a git repository yet: the list above is all there is to say.
    }
    console.log(changed.length ? `Written: ${changed.join(', ')}` : 'Nothing changed since the last release.')
    console.log(`Checked with the app's public key: it fits. The list is from ${generated}.`)
    if (status) console.log(`To publish, look at these files, commit them together and push:\n${status}`)
    return
  }
  const wrong = checkAll(root)
  if (what === 'verify') {
    const pagesStale = writePages(root, true)
    if (pagesStale.length) wrong.pages = pagesStale.map((p) => `${p} is not what the entries say`)
    const list = verifyList(root)
    if (list.length) wrong.list = list
  }
  if (Object.keys(wrong).length) throw new Error(told(wrong))
  console.log(`${ids(root).length} entries, all in order.`)
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  try {
    await main(process.argv.slice(2))
  } catch (e) {
    console.error(e.message)
    process.exitCode = 1
  }
}
