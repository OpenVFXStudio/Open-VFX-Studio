import { generateKeyPairSync } from 'node:crypto'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync, renameSync } from 'node:fs'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { afterEach, describe, expect, it, vi } from 'vitest'
// @ts-expect-error plain .mjs script
import { addRecord, checkAll, checkEntry, JOBS, release, sizedLock, verifyList, writePages } from './collection.mjs'
// @ts-expect-error plain .mjs script
import { buildIndex, inRepository, newKey, publicHex } from './registry-sign.mjs'

const dirs: string[] = []
const tmp = () => {
  const d = mkdtempSync(path.join(tmpdir(), 'ovs-coll-'))
  dirs.push(d)
  return d
}
afterEach(() => dirs.splice(0).forEach((d) => rmSync(d, { recursive: true, force: true })))

const BARE = `numpy==2.4.0 \\\n    --hash=sha256:${'d'.repeat(64)}\ncolorama==0.4.6 ; sys_platform == 'win32' --hash=sha256:${'e'.repeat(64)}\n`
const LOCK = `numpy==2.4.0 \\\n    --hash=sha256:${'d'.repeat(64)}\n    # size 13000000\ncolorama==0.4.6 ; sys_platform == 'win32' --hash=sha256:${'e'.repeat(64)}\n    # size 25000\n`
const ADAPTER = 'import torch\n\n\ndef generate(inputs, out, report):\n    torch.load(str(out / "x"), map_location="cpu", weights_only=True)\n'
const ran = { date: '2026-12-20', system: 'windows', card: 'RTX 5090', driver: '621.24', work: '10 s of speech', seconds: 2.5 }

// eslint-disable-next-line @typescript-eslint/no-explicit-any
const recipe = (over: Record<string, any> = {}): any => ({
  id: 'cleaner', name: 'Cleaner', kind: 'audio', capabilities: ['clean-sound'], summary: 'Takes noise out. Leaves the voice.', summaryKo: '잡음을 지워요. 목소리는 남겨요.',
  guide: 'Give it a clip. Source: https://example.org', license: 'MIT', commercial: true, vramGb: 4, diskGb: 1,
  python: { torch: true, packages: ['numpy'], lock: 'lock.txt' },
  files: [{ repo: 'acme/cleaner', revision: 'a'.repeat(40), allow: ['model.pth'], sha256: { 'model.pth': 'b'.repeat(64) } }],
  inputs: [], output: 'audio', needsOvs: '0.2.0', job: { id: 'clean-sound', contract: 1 },
  builds: {
    cuda: { state: 'tried', tried: [ran] }, cpu: { state: 'not-tried' }, mps: { state: 'not-tried' },
    rocm: { state: 'does-not-run', why: 'Runs on the processor.' }, xpu: { state: 'does-not-run', why: 'Runs on the processor.' },
  },
  ...over,
})

function collection(r = recipe(), files: Record<string, string> = {}) {
  const root = tmp()
  const dir = path.join(root, 'models', 'cleaner')
  mkdirSync(dir, { recursive: true })
  for (const [name, body] of Object.entries({ 'recipe.json': JSON.stringify(r, null, 2) + '\n', 'adapter.py': ADAPTER, 'lock.txt': LOCK, ...files }))
    writeFileSync(path.join(dir, name), body)
  return { root, dir }
}

const wrongWith = (over: Record<string, unknown>, files?: Record<string, string>) => checkEntry(collection(recipe(over), files).dir).join('\n')
const cuda = (build: Record<string, unknown>) => ({ builds: { ...recipe().builds, cuda: build } })

describe('what an adapter asks ffmpeg for', () => {
  const asking = (args: string) => wrongWith({}, { 'adapter.py': `${ADAPTER}\n\ndef size(path):\n    from ovs_engine.util import ffmpeg\n    return run([ffmpeg(), ${args}])\n` })
  it('is in OVS\'s own build', () => {
    expect(asking('"-i", path, "-frames:v", "1", "-c:v", "png", "-f", "image2pipe", "-"')).toBe('')
    expect(asking('"-i", path, "-frames:v", "1", "-c:v", "ppm", "-f", "image2pipe", "-"')).toMatch(/adapter\.py asks ffmpeg for something OVS's own does not have: encoder ppm/)
  })
})

describe('an entry whose weights come in several sizes', () => {
  const of = (file: string) => [{ repo: 'acme/cleaner', revision: 'a'.repeat(40), allow: [file], sha256: { [file]: 'b'.repeat(64) } }]
  const big = { id: 'int4', vramGb: 28, diskGb: 24, files: of('int4.safetensors'), tried: [ran] }
  const small = { id: '2-bit', vramGb: 15, diskGb: 12, files: of('two.gguf'), limits: 'Rare voices are less exact.', settings: { gguf: 'two.gguf' }, tried: [ran] }
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const sizes = (versions: any[], more = {}) => ({ ...cuda({ state: 'tried', adapter: 'adapter-cuda.py', versions, ...more }) })
  const own = { 'adapter-cuda.py': ADAPTER }
  const wrong = (versions: unknown[], more = {}) => wrongWith(sizes(versions, more), own)

  it('is in order, the best first', () => expect(wrong([big, small])).toBe(''))

  it('names what is not', () => {
    expect(wrong([small, big])).toContain('int4 needs more memory than 2-bit before it')
    expect(wrong([big, { ...small, id: 'int4' }])).toContain('two versions are called int4')
    expect(wrong([big, { ...small, files: undefined }])).toContain('2-bit names no file')
    expect(wrong([big, { ...small, vramGb: undefined }])).toContain('2-bit does not say its vramGb')
    expect(wrong([big, { ...small, tries: 1 }])).toContain('a field nobody reads: tries')
    expect(wrong([big, { ...small, files: [{ ...of('two.gguf')[0], sha256: {} }] }])).toContain('two.gguf has no SHA-256')
    expect(wrong([big], {})).toContain('one version is no choice')
    expect(wrong([big, small], { tried: [ran] })).toContain('records belong to its versions')
    expect(wrong([{ ...big, tried: undefined }, { ...small, tried: undefined }])).toContain('says tried and has no record')
  })

  it('stands in the list with each size and without the hashes', () => {
    const { root } = collection(recipe(sizes([big, small])), own)
    const { versions } = buildIndex(path.join(root, 'models')).recipes[0].card.builds.cuda
    expect(versions.map((v: { id: string; vramGb: number }) => [v.id, v.vramGb])).toEqual([['int4', 28], ['2-bit', 15]])
    expect(JSON.stringify(versions)).not.toMatch(/sha256|settings/)
  })

  it('has a row for each size on its page', () => {
    const { root, dir } = collection(recipe(sizes([big, small])), own)
    writePages(root)
    const page = readFileSync(path.join(dir, 'README.md'), 'utf8')
    expect(page).toMatch(/\| NVIDIA \(CUDA\), int4 \| Tried \|.*28 GB of graphics memory\. 24 GB to download\./)
    expect(page).toMatch(/\| NVIDIA \(CUDA\), 2-bit \| Tried \|.*Rare voices are less exact\..*15 GB/)
    expect(page).toContain('OVS takes the first one your card holds')
    expect(page).toContain('two.gguf')
  })

  it('takes the record of one size', () => {
    const { root, dir } = collection(recipe(sizes([big, { ...small, tried: undefined }])), own)
    expect(addRecord(root, 'cleaner', 'cuda/2-bit', { ...ran, vramGb: 16 })).toEqual([])
    const [, got] = JSON.parse(readFileSync(path.join(dir, 'recipe.json'), 'utf8')).builds.cuda.versions
    expect([got.vramGb, got.tried]).toEqual([16, [ran]])
    expect(addRecord(root, 'cleaner', 'cuda/8-bit', ran)[0]).toContain('no version 8-bit')
    expect(addRecord(root, 'cleaner', 'cuda', ran)[0]).toContain('cuda/int4')
  })
})

describe('a model of several parts', () => {
  const at = (file: string) => ({ repo: 'acme/painter', revision: 'a'.repeat(40), allow: [file], sha256: { [file]: 'b'.repeat(64) } })
  const variant = (over = {}) => ({ id: 'q6', precision: 'q6', format: 'gguf', file: 'q6.gguf', files: at('q6.gguf'), vramGb: 12, diskGb: 11, ...over })
  const parts = (over = {}, more = {}) => ({
    id: 'painter', name: 'Painter', packages: [{ name: 'gguf', licence: 'MIT' }], rules: 5,
    parts: { transformer: { role: 'denoiser', variants: [variant(over)] }, vae: { role: 'decoder', precision: 'fp32', variants: [variant({ id: 'bf16', precision: 'bf16', format: 'safetensors', file: undefined, files: at('vae.safetensors') })] } },
    ...more,
  })
  const CODE = 'def build(parts, files):\n    parts["vae"].eval()\n    return parts\n\n\ndef run(pipe, inputs, out, report):\n    report.check()\n'
  const builds = { ...recipe().builds, cuda: { state: 'tried', tried: [ran] }, cpu: { state: 'does-not-run', why: 'Too large.' }, mps: { state: 'does-not-run', why: 'Written for NVIDIA cards.' } }
  function painter(over = {}, family: unknown = parts(), code: string | null = CODE, extra: Record<string, string> = {}) {
    const root = tmp()
    const dir = path.join(root, 'models', 'painter')
    mkdirSync(dir, { recursive: true })
    const r = recipe({ id: 'painter', name: 'Painter', kind: 'video', capabilities: ['text-to-video'], output: 'video', job: undefined, family: 'painter', python: { torch: true, packages: ['diffusers>=0.43'] }, files: [at('model_index.json')], builds, needsOvs: '0.2.2', ...over })
    const files = { 'recipe.json': JSON.stringify(r), ...(family ? { 'family.json': JSON.stringify(family) } : {}), ...(code === null ? {} : { 'family.py': code }), ...extra }
    for (const [name, body] of Object.entries(files)) writeFileSync(path.join(dir, name), body)
    return { root, dir }
  }
  const wrong = (...of: Parameters<typeof painter>) => checkEntry(painter(...of).dir).join('\n')

  it('is in order', () => expect(wrong()).toBe(''))

  it.each([
    ['no parts beside it', wrong({}, null), 'family.json is missing'],
    ['no code beside it', wrong({}, parts(), null), 'family.py is missing'],
    ["another entry's family", wrong({ family: 'cleaner' }), 'its family is its own, called painter'],
    ['parts for an OVS that knows none', wrong({ needsOvs: '0.2.1' }), 'a family needs OVS 0.2.2 or newer'],
    ['parts nobody asks for', wrong({ family: undefined }), 'family.json is there and the recipe names no family'],
    ['parts of another name', wrong({}, parts({}, { id: 'other' })), 'family.json is of other'],
    ['a file without its hash', wrong({}, parts({ files: { ...at('q6.gguf'), sha256: {} } })), 'transformer/q6: q6.gguf has no SHA-256'],
    ['a pattern', wrong({}, parts({ files: { ...at('q6.gguf'), allow: ['*.gguf'] } })), 'is a pattern'],
    ['a size without its memory', wrong({}, parts({ vramGb: 0 })), 'transformer/q6 does not say its vramGb'],
    ['a role no OVS knows', wrong({}, parts({}, { parts: { transformer: { role: 'denoizer', variants: [variant()] } } })), 'the part transformer: denoizer is no role'],
    ['a precision of a part no OVS loads in', wrong({}, parts({}, { parts: { transformer: { role: 'denoiser', precision: 'q6', variants: [variant()] } } })), 'the part transformer: q6 is no precision'],
    ['a size no OVS knows', wrong({}, parts({ precision: 'q7' })), 'transformer/q6: q7 is no precision'],
    ['a form no OVS reads', wrong({}, parts({ format: 'ggml' })), 'transformer/q6: ggml is no format'],
    ['a file it does not fetch', wrong({}, parts({ file: 'q8.gguf' })), 'transformer/q6 loads q8.gguf, which it does not fetch'],
    ["a package OVS's engine has not", wrong({}, parts({}, { packages: [{ name: 'gradio', licence: 'Apache-2.0' }] })), 'gradio is not in OVS'],
    ['a package of its recipe', wrong({ python: { torch: true, packages: ['gradio'] } }), 'gradio is not in OVS'],
    ['a field nobody reads', wrong({}, parts({}, { source: 'agent' })), 'a field nobody reads: source'],
    ['code that is no family', wrong({}, parts(), 'def build(parts, files): pass\n'), 'family.py does not define run'],
    ['code that runs code', wrong({}, parts(), CODE + 'eval("1")\n'), 'family.py uses eval('],
    ['pickles', wrong({}, parts(), CODE + 'torch.load(x)\n'), 'without weights_only=True'],
    ['an adapter of its own', wrong({ builds: { ...builds, cuda: { ...builds.cuda, adapter: 'adapter-cuda.py' } } }), 'the cuda build: a family has no adapter'],
  ])('refuses %s', (_name, said, why) => expect(said).toContain(why))

  it('stands in the list with its parts and without their hashes', () => {
    const { root } = painter()
    const [entry] = buildIndex(path.join(root, 'models')).recipes
    expect(entry.family.parts.transformer.variants[0]).toEqual({ ...variant(), files: { repo: 'acme/painter', revision: 'a'.repeat(40), allow: ['q6.gguf'] } })
    expect(entry.files.map((f: { path: string }) => f.path)).toEqual(['recipe.json', 'family.json', 'family.py'])
    expect(entry.files.some((f: object) => 'for' in f)).toBe(false)
  })

  it('names every size on its page, under the job it does', () => {
    const { root, dir } = painter()
    writePages(root)
    const page = readFileSync(path.join(dir, 'README.md'), 'utf8')
    expect(page).toContain('| transformer | q6 | 12 GB | 11 GB |')
    expect(page).toContain('[acme/painter](https://huggingface.co/acme/painter/tree/' + 'a'.repeat(40) + ')')
    expect(existsSync(path.join(root, 'jobs', 'video.md'))).toBe(true)
  })
})

describe('the sizes in a list of packages', () => {
  const wheel = (size: number, h: string) => ({ packagetype: 'bdist_wheel', size, digests: { sha256: h.repeat(64) } })
  const ask = async (name: string) => (name === 'numpy' ? [wheel(12_000_000, 'd'), wheel(99, 'a'), { ...wheel(5e9, 'd'), packagetype: 'sdist' }] : [wheel(25_000, 'e')])

  it('writes the largest wheel of its hashes after each package, and the same again', async () => {
    const said = LOCK.replace('13000000', '12000000')
    expect(await sizedLock(BARE, ask)).toBe(said)
    expect(await sizedLock(said, ask)).toBe(said)
  })

  it('stops at a package with no wheel of its hashes', async () => {
    await expect(sizedLock(BARE, async () => [wheel(1, 'c')])).rejects.toThrow(/numpy 2\.4\.0/)
  })
})

describe('checking an entry', () => {
  it('takes a whole one', () => expect(checkEntry(collection().dir)).toEqual([]))

  it('takes one that a runner of the engine runs, with the network in its adapter', () => {
    const net = 'from ovs_engine.util import torchscript_weights\n\n\ndef network(folder):\n    return torchscript_weights(folder / "model.pth")\n'
    expect(wrongWith({ runner: 'inpaint' }, { 'adapter.py': net })).toBe('')
    expect(wrongWith({ runner: 'inpaint' }, { 'adapter.py': 'import torch\n\nnet = torch.jit.load("model.pth")\n' })).toContain('torch.jit.load, which can run code')
  })

  it('takes a run of this morning where the day began before it did in London', () => {
    vi.stubEnv('TZ', 'Asia/Seoul')
    vi.useFakeTimers({ now: new Date('2026-12-22T23:40:00Z') })
    const wrong = wrongWith(cuda({ state: 'tried', tried: [{ ...ran, date: '2026-12-23' }] }))
    vi.useRealTimers()
    vi.unstubAllEnvs()
    expect(wrong).toBe('')
  })

  it('takes a run of today in Seoul where it is still yesterday, as on the server of the check', () => {
    vi.stubEnv('TZ', 'UTC')
    vi.useFakeTimers({ now: new Date('2026-12-26T15:59:00Z') })
    const on = (date: string) => wrongWith(cuda({ state: 'tried', tried: [{ ...ran, date }] }))
    const [today, later] = [on('2026-12-27'), on('2026-12-28')]
    vi.useRealTimers()
    vi.unstubAllEnvs()
    expect(today).toBe('')
    expect(later).toContain('no real date')
  })

  it.each([
    ['a card it says nothing of', { builds: { cuda: { state: 'not-tried' } } }, 'it says nothing of mps'],
    ['tried without its record', cuda({ state: 'tried' }), 'says tried and has no record'],
    ['a record without a driver', cuda({ state: 'tried', tried: [{ ...ran, driver: undefined }] }), 'no driver or seconds'],
    ['a run of tomorrow', cuda({ state: 'tried', tried: [{ ...ran, date: '2999-01-01' }] }), 'no real date'],
    ['a build that does not run and does not say why', cuda({ state: 'does-not-run' }), 'does not say why'],
    ['a job OVS does not have', { job: { id: 'clean-sound', contract: 9 } }, 'no job clean-sound by contract 9'],
    ['a file without its hash', { files: [{ repo: 'a/b', revision: 'a'.repeat(40), allow: ['m.safetensors'] }] }, 'm.safetensors has no SHA-256'],
    ['a pattern for files', { files: [{ repo: 'a/b', revision: 'a'.repeat(40), allow: ['*.json'] }] }, 'name each file'],
    ['code out of the download', { remoteCode: true, revision: 'a'.repeat(40) }, 'only adapters we wrote'],
    ['a branch for a commit', { files: [{ repo: 'a/b', revision: 'main', allow: [] }] }, 'not pinned to a commit'],
    ['a field nobody reads', { vram: 4 }, 'nobody reads: vram'],
    ['a file of one kind of PC with the name for all', { builds: { cuda: { state: 'not-tried' }, ...Object.fromEntries(['cpu', 'mps', 'rocm', 'xpu'].map((k) => [k, { state: 'does-not-run', why: 'No.' }])) } }, 'only cuda uses adapter.py: call it adapter-cuda.py'],
    ['a package outside the lock', { python: { packages: ['scipy'], lock: 'lock.txt' } }, 'does not have scipy'],
  ])('refuses %s', (_name, over, why) => expect(wrongWith(over)).toContain(why))

  const published = (over = {}) => ({ files: [], releases: [{ url: 'https://github.com/acme/net/releases/download/v1.2/net.pth', size: 9, sha256: 'b'.repeat(64), ...over }] })

  it("takes files from their makers' GitHub release", () => {
    expect(wrongWith(published())).toBe('')
    expect(wrongWith(published(), { 'adapter.py': 'load_model()' })).toContain('net.pth can hold code')
  })

  it.each([
    ['another host', published({ url: 'https://example.com/acme/net/releases/download/v1.2/net.pth' }), 'is not https://github.com/'],
    ['no https', published({ url: 'http://github.com/acme/net/releases/download/v1.2/net.pth' }), 'is not https://github.com/'],
    ['a way out of the folder', published({ url: 'https://github.com/acme/net/releases/download/v1.2/..' }), 'is not https://github.com/'],
    ['a query', published({ url: 'https://github.com/acme/net/releases/download/v1.2/net.pth?x=1' }), 'is not https://github.com/'],
    ['a file of a branch', published({ url: 'https://github.com/acme/net/raw/main/net.pth' }), 'is not https://github.com/'],
    ['a release file without its hash', published({ sha256: undefined }), 'has no SHA-256'],
    ['a release file without its size', published({ size: 0 }), 'does not say its size'],
    ['no file at all', { files: [] }, 'names no file'],
  ])('refuses %s', (_name, over, why) => expect(wrongWith(over)).toContain(why))

  it.each([
    ['a pickle opened without weights_only', { 'adapter.py': 'torch.load(open(p, "rb"))' }, 'without weights_only=True'],
    ['one of two opened without it', { 'adapter.py': `${ADAPTER}torch.load(f(x), weights_only=False)` }, 'without weights_only=True'],
    ['a report asked for what OVS does not always have', { 'adapter.py': `${ADAPTER}    report.check()\n` }, 'report.check'],
    ['a report asked when it was stopped', { 'adapter.py': `${ADAPTER}    if report.cancelled: return\n` }, 'report.cancelled'],
    ['a pickle nobody opens in sight', { 'adapter.py': 'load_model()' }, 'can hold code'],
    ['pickle itself', { 'adapter.py': `import pickle\n${ADAPTER}` }, 'uses pickle'],
    ['weights in the entry', { 'model.safetensors': 'x' }, 'does not belong'],
    ['a lock with an address in it', { 'lock.txt': `${LOCK}--index-url https://evil.example\n` }, 'not name==version'],
    ['a lock without the size of its packages', { 'lock.txt': LOCK.replace('    # size 25000\n', '') }, 'does not say the size of colorama'],
    ['a licence under another name', { 'LICENSE.txt': 'MIT' }, 'LICENSE.txt does not belong'],
    ['a notice as long as a program', { NOTICE: 'x'.repeat(65 * 1024) }, 'NOTICE is longer than 64 KB'],
    ['a licence that is no text', { LICENSE: 'MIT\0\x01' }, 'LICENSE is not plain text'],
    ['an empty licence', { LICENSE: ' \n' }, 'LICENSE is empty'],
    ['Windows line ends', { 'adapter.py': ADAPTER.replace(/\n/g, '\r\n') }, 'line ends'],
  ])('refuses %s', (_name, files, why) => expect(wrongWith({}, files as Record<string, string>)).toContain(why))

  it("takes the makers' LICENSE and NOTICE, signed like the rest and never read as code", () => {
    // Its words are no code: a text that names pickle or torch.load is a text.
    const { root, dir } = collection(recipe(), { LICENSE: 'MIT License\n\nCopyright (c) 2025 Somebody\n', NOTICE: 'Uses pickle and torch.load(x) — nothing else.\n' })
    expect(checkEntry(dir)).toEqual([])
    const listed = buildIndex(path.join(root, 'models')).recipes[0].files.map((f: { path: string }) => f.path)
    expect(listed).toEqual(['recipe.json', 'LICENSE', 'NOTICE', 'adapter.py', 'lock.txt'])
  })

  it('knows the same jobs as the app', () => {
    const rs = readFileSync('crates/ovs-core/src/models/builds.rs', 'utf8')
    const table = rs.match(/pub const JOBS[^=]*= \[([^;]+)\];/)![1]!
    expect(Object.fromEntries([...table.matchAll(/\("([a-z-]+)", (\d+)\)/g)].map((m) => [m[1], Number(m[2])]))).toEqual(JOBS)
  })

  it('takes a line on what each version changed, in two languages, and shows it on the page', () => {
    const news = [{ date: '2026-12-22', text: 'Twice as fast.', textKo: '두 배 빨라요.' }, { date: '2026-12-20', text: 'Keeps whispers.', textKo: '속삭임을 남겨요.' }]
    expect(wrongWith({ news })).toBe('')
    expect(wrongWith({ news: [news[1], news[0]] })).toContain('the newest comes first')
    expect(wrongWith({ news: [] })).toContain('news is a list')
    expect(wrongWith({ news: [{ date: '2026-12-22', text: 'Faster.' }] })).toContain('textKo is one line')
    expect(wrongWith({ news: [{ ...news[0], text: 'x'.repeat(161) }] })).toContain('at most 160')
    expect(wrongWith({ news: [{ ...news[0], date: '22.12.' }] })).toContain('the day it came out')
    const { root } = collection(recipe({ news }))
    writePages(root)
    expect(readFileSync(path.join(root, 'models/cleaner/README.md'), 'utf8')).toContain('## What changed\n\n- 2026-12-22: Twice as fast.\n- 2026-12-20: Keeps whispers.\n')
  })

  it('refuses an entry that is withdrawn and still there', () => {
    const { root } = collection()
    writeFileSync(path.join(root, 'withdrawn.json'), JSON.stringify([{ id: 'cleaner', why: 'Broken.', date: '2026-12-21' }]))
    expect(checkAll(root)['withdrawn.json']).toEqual(['cleaner is withdrawn and still in models/'])
  })
})

describe('files for some kinds of PC', () => {
  const mac = (over = {}) => ({ builds: { ...recipe().builds, mps: { state: 'not-tried', adapter: 'adapter-mps.py', ...over } } })
  it('are named after them', () => {
    expect(wrongWith(mac(), { 'adapter-mps.py': ADAPTER })).toBe('')
    expect(wrongWith(mac({ adapter: 'adapter-cuda.py' }), { 'adapter-cuda.py': ADAPTER })).toContain('adapter-cuda.py is used by mps')
    const amd = (win: string, linux: string) => ({ builds: { ...recipe().builds, rocm: undefined, 'windows-rocm': { state: 'not-tried', adapter: win }, 'linux-rocm': { state: 'not-tried', adapter: linux } } })
    expect(wrongWith(amd('adapter-rocm.py', 'adapter-rocm.py'), { 'adapter-rocm.py': ADAPTER })).toBe('')
    expect(wrongWith(amd('adapter-windows-rocm.py', 'adapter-linux-rocm.py'), { 'adapter-windows-rocm.py': ADAPTER, 'adapter-linux-rocm.py': ADAPTER })).toBe('')
    expect(wrongWith(amd('adapter-linux-rocm.py', 'adapter-linux-rocm.py'), { 'adapter-linux-rocm.py': ADAPTER })).toContain('adapter-linux-rocm.py is used by windows-rocm')
  })
  it('are refused when nobody uses them', () => expect(wrongWith({}, { 'adapter-cuda.py': ADAPTER })).toContain('no build uses adapter-cuda.py'))

  it('stand in the list with who they are for, beside a card that says what a person chooses by', () => {
    const r = recipe({ ...mac(), inputs: [{ id: 'keep', type: 'choice', label: 'Keep', hint: 'A long hint.', options: ['a'] }] })
    r.builds.cuda.tried = [{ ...ran, date: '2026-12-01' }, ran, { ...ran, system: 'linux', date: '2026-11-01' }]
    r.builds.cuda.settings = { tile: 256 }
    const { root } = collection(r, { 'adapter-mps.py': ADAPTER, LICENSE: 'MIT' })
    const index = buildIndex(path.join(root, 'models'), '2026-12-24T00:00:00Z')
    expect(index.version).toBe(3)
    const [e] = index.recipes
    expect(e.files.map((f: { path: string; for?: string[] }) => [f.path, f.for])).toEqual([
      ['recipe.json', undefined], ['LICENSE', undefined], ['adapter-mps.py', ['mps']], ['adapter.py', ['cuda', 'cpu']], ['lock.txt', undefined],
    ])
    expect(e.card).toMatchObject({ id: 'cleaner', name: 'Cleaner', summaryKo: '잡음을 지워요. 목소리는 남겨요.', job: { id: 'clean-sound', contract: 1 } })
    expect(e.card.guide).toBeUndefined()
    expect(e.card.inputs).toEqual([{ id: 'keep', type: 'choice', label: 'Keep', options: ['a'] }])
    expect(e.card.files).toEqual([{ repo: 'acme/cleaner', revision: 'a'.repeat(40), allow: ['model.pth'] }])
    // The newest run of each system.
    expect(e.card.builds.cuda).toEqual({ state: 'tried', tried: [ran, { ...ran, system: 'linux', date: '2026-11-01' }] })
    // colorama is for Windows only.
    expect(e.card.python.lockBytes).toEqual({ windows: 13025000, linux: 13000000, macos: 13000000 })
  })
})

describe('the pages', () => {
  it('say what the entry says', () => {
    const { root, dir } = collection()
    expect(writePages(root)).toEqual(['README.md', 'README.ko.md', 'jobs/clean-up-sound.md', 'jobs/clean-up-sound.ko.md', 'models/cleaner/README.md'])
    expect(writePages(root)).toEqual([])
    expect(readFileSync(path.join(root, 'README.md'), 'utf8')).toContain('| [Clean up sound](jobs/clean-up-sound.md) | 1 | Cleaner |')
    // It holds adapters, no models, and says so first.
    expect(readFileSync(path.join(root, 'README.md'), 'utf8')).toMatch(/# Model adapters for Open VFX Studio[\s\S]*There are no models in here\./)
    expect(readFileSync(path.join(root, 'README.ko.md'), 'utf8')).toMatch(/# Open VFX Studio 모델 어댑터[\s\S]*모델은 여기 없어요\./)
    expect(readFileSync(path.join(root, 'README.ko.md'), 'utf8')).toContain('| [소리 깨끗하게](jobs/clean-up-sound.ko.md) | 1 | Cleaner |')
    const job = readFileSync(path.join(root, 'jobs', 'clean-up-sound.md'), 'utf8')
    expect(job).toContain('| [Cleaner](../models/cleaner/README.md)<br><sub>Takes noise out.</sub> | ✓ | CPU | CPU | ○ | ○ | MIT |')
    expect(readFileSync(path.join(root, 'jobs', 'clean-up-sound.ko.md'), 'utf8')).toContain('<sub>잡음을 지워요.</sub>')
    const page = readFileSync(path.join(dir, 'README.md'), 'utf8')
    expect(page).toContain('`ovs.cleaner`')
    expect(page).toContain('10 s of speech, 2.5 s (2026-12-20, RTX 5090, Windows, driver 621.24)')
  })

  it('have a heading for what makes speech, music and sounds', () => {
    for (const [ability, en, ko] of [['text-to-speech', 'Speech', '말소리'], ['text-to-music', 'Music', '음악'], ['text-to-sound-effects', 'Sound effects', '효과음']] as const) {
      const { root } = collection(recipe({ job: undefined, capabilities: [ability, 'text-to-audio'] }))
      writePages(root)
      const slug = en.toLowerCase().replace(' ', '-')
      expect(readFileSync(path.join(root, 'README.md'), 'utf8')).toContain(`| [${en}](jobs/${slug}.md) | 1 | Cleaner |`)
      expect(readFileSync(path.join(root, 'README.ko.md'), 'utf8')).toContain(`| [${ko}](jobs/${slug}.ko.md) | 1 | Cleaner |`)
    }
  })

  it('go away with the last model of their job, and keep a notice written by hand', () => {
    const { root, dir } = collection()
    writePages(root)
    const front = path.join(root, 'README.md')
    const notice = '<!-- notice -->\n> **Not out yet.**\n<!-- /notice -->'
    writeFileSync(front, readFileSync(front, 'utf8').replace('\n## Install', `\n${notice}\n\n## Install`))
    expect(writePages(root, true)).toEqual([])
    writeFileSync(path.join(dir, 'recipe.json'), JSON.stringify(recipe({ job: undefined, capabilities: ['depth'] })))
    expect(writePages(root, true)).toContain('jobs/clean-up-sound.md')
    writePages(root)
    expect(existsSync(path.join(root, 'jobs', 'clean-up-sound.md'))).toBe(false)
    expect(readFileSync(front, 'utf8')).toContain(notice)
    expect(readFileSync(front, 'utf8')).toContain('[Depth and pose](jobs/depth-and-pose.md)')
  })

  it("name the makers' release", () => {
    const { root, dir } = collection(recipe({ files: [], releases: [{ url: 'https://github.com/acme/net/releases/download/v1.2/net.pth', size: 9, sha256: 'b'.repeat(64) }] }))
    writePages(root)
    const text = readFileSync(path.join(dir, 'README.md'), 'utf8')
    expect(text).toContain("- [acme/net](https://github.com/acme/net/releases/tag/v1.2), its makers' release v1.2: net.pth")
  })

  it('names a model that was the program\'s own by the id it has in OVS, as OVS does', () => {
    const { root, dir } = collection(recipe())
    renameSync(dir, path.join(path.dirname(dir), 'z-image-turbo'))
    const now = path.join(path.dirname(dir), 'z-image-turbo')
    writeFileSync(path.join(now, 'recipe.json'), JSON.stringify({ ...recipe(), id: 'z-image-turbo' }))
    writePages(root)
    expect(readFileSync(path.join(now, 'README.md'), 'utf8')).toContain('(`z-image-turbo`)')
    const plain = /PLAIN: &\[&str\] = &\[([^\]]*)\]/.exec(readFileSync('crates/ovs-core/src/models/collection.rs', 'utf8'))
    expect(plain?.[1]).toBe('"z-image-turbo"')
  })

  it('says of a model of the program that only its adapter is there', () => {
    const { root, dir } = collection(recipe({ shipped: true }))
    writePages(root)
    const [en, ko, page] = [path.join(root, 'jobs', 'clean-up-sound.md'), path.join(root, 'jobs', 'clean-up-sound.ko.md'), path.join(dir, 'README.md')].map((f) => readFileSync(f, 'utf8'))
    expect(en).toContain('Takes noise out. OVS has the adapter; the model is downloaded.</sub>')
    expect(ko).toContain('잡음을 지워요. 어댑터는 OVS에 있고, 모델은 설치할 때 받아요.</sub>')
    expect(page).toContain('OVS has the adapter already; the model is downloaded when you install it.')
    for (const text of [en, ko, page]) expect(text).not.toMatch(/[Cc]omes with O|OVS에 들어 있어요/)
  })

  it('lists the cards in the same order, however the entry has them', () => {
    const { root, dir } = collection()
    const file = path.join(dir, 'recipe.json')
    const r = JSON.parse(readFileSync(file, 'utf8'))
    writeFileSync(file, JSON.stringify({ ...r, builds: Object.fromEntries(Object.entries(r.builds).reverse()) }))
    writePages(root)
    const rows = readFileSync(path.join(dir, 'README.md'), 'utf8').matchAll(/^\| (NVIDIA|AMD|Intel|Mac|No card)\b/gm)
    expect([...rows].map((m) => m[1])).toEqual(['NVIDIA', 'AMD', 'Intel', 'Mac', 'No card'])
  })

  it('one command writes a run into the entry, and takes no half of one', () => {
    const { root, dir } = collection()
    expect(addRecord(root, 'cleaner', 'cpu', { ...ran, seconds: undefined })).toEqual(['a record of cpu has no driver or seconds, and no note why'])
    expect(JSON.parse(readFileSync(path.join(dir, 'recipe.json'), 'utf8'))).toEqual(recipe())
    expect(addRecord(root, 'cleaner', 'cpu', { ...ran, card: 'Some CPU', limits: 'Slow.', vramGb: 3 })).toEqual([])
    const cpu = JSON.parse(readFileSync(path.join(dir, 'recipe.json'), 'utf8')).builds.cpu
    expect(cpu).toEqual({ state: 'tried', tried: [{ ...ran, card: 'Some CPU' }], limits: 'Slow.', vramGb: 3 })
    expect(readFileSync(path.join(root, 'jobs', 'clean-up-sound.md'), 'utf8')).toContain('| ✓ | CPU | CPU | ○ | ✓ |')
    expect(addRecord(root, 'cleaner', 'mps', { why: 'It needs CUDA.' })).toEqual([])
    expect(JSON.parse(readFileSync(path.join(dir, 'recipe.json'), 'utf8')).builds.mps).toEqual({ state: 'does-not-run', why: 'It needs CUDA.' })
  })
})

describe('a release', () => {
  const pem = () => generateKeyPairSync('ed25519').privateKey.export({ type: 'pkcs8', format: 'pem' }) as string
  const at = (iso: string) => new Date(iso)
  const keyIn = (dir: string, body: string) => {
    writeFileSync(path.join(dir, 'k.pem'), body)
    return path.join(dir, 'k.pem')
  }

  it('checks, writes and signs, and its own result fits', () => {
    const { root, dir } = collection()
    const mine = pem()
    const [key, hex] = [keyIn(tmp(), mine), publicHex(mine)]
    const first = release(root, key, { hex, now: at('2026-12-23T00:00:00Z') })
    expect(first.changed).toContain('models/index.json.sig')
    expect(verifyList(root, hex)).toEqual([])
    const index = JSON.parse(readFileSync(path.join(root, 'models', 'index.json'), 'utf8'))
    expect([index.version, index.withdrawn, index.recipes[0].needsOvs]).toEqual([3, [], '0.2.0'])
    expect(index.recipes[0].files.map((f: { path: string }) => f.path)).toEqual(['recipe.json', 'adapter.py', 'lock.txt'])
    // Again with nothing new: the same list.
    expect(release(root, key, { hex, now: at('2026-12-24T00:00:00Z') })).toEqual({ changed: [], generated: first.generated })
    // Any change of an entry shows; a clock that went back does not make an older list.
    writeFileSync(path.join(dir, 'adapter.py'), `${ADAPTER}\n`)
    expect(verifyList(root, hex)).toEqual(['an entry changed since the list was signed'])
    // Who has it is asked to update: not without saying what for.
    expect(() => release(root, key, { hex, now: at('2026-12-24T00:00:00Z') })).toThrow(/what changed.*cleaner/)
    expect(verifyList(root, hex)).toEqual(['an entry changed since the list was signed'])
    const news = [{ date: '2026-12-24', text: 'Twice as fast.', textKo: '두 배 빨라요.' }]
    writeFileSync(path.join(dir, 'recipe.json'), JSON.stringify(recipe({ news }), null, 2) + '\n')
    expect(() => release(root, key, { hex, now: at('2026-12-22T00:00:00Z') })).toThrow(/clock/)
    // Another key's signature does not pass.
    expect(verifyList(root, publicHex(pem()))[0]).toContain('does not fit')
  })

  it('stops with a plain sentence, writes nothing, and never names the key', () => {
    const { root } = collection()
    const mine = pem()
    const hex = publicHex(mine)
    const repo = tmp()
    mkdirSync(path.join(repo, '.git'))
    mkdirSync(path.join(repo, 'deep'))
    const cases: [string, RegExp, string?][] = [
      [path.join(tmp(), 'gone.pem'), /no key file/],
      [keyIn(tmp(), 'hello'), /not a key/],
      [keyIn(tmp(), pem()), /not the one the app trusts/],
      [keyIn(path.join(repo, 'deep'), mine), /inside a git repository/],
    ]
    for (const [key, why] of cases) {
      let said = ''
      try {
        release(root, key, { hex })
      } catch (e) {
        said = (e as Error).message
      }
      expect(said).toMatch(why)
      expect(said).not.toContain(path.dirname(key))
    }
    expect(() => release(root, undefined, { hex })).toThrow(/--key/)
    writeFileSync(path.join(root, 'models', 'cleaner', 'weights.bin'), 'x')
    expect(() => release(root, keyIn(tmp(), mine), { hex })).toThrow(/weights\.bin does not belong/)
    expect(existsSync(path.join(root, 'README.md'))).toBe(false)
    expect(existsSync(path.join(root, 'models', 'index.json'))).toBe(false)
  })

  it('makes a key outside a repository only, and replaces none', () => {
    const dir = path.join(tmp(), 'keys')
    const hex = newKey(dir)
    expect(publicHex(readFileSync(path.join(dir, 'private.pem'), 'utf8'))).toBe(hex)
    expect(() => newKey(dir)).toThrow(/already/)
    const repo = tmp()
    mkdirSync(path.join(repo, '.git'))
    expect(inRepository(path.join(repo, 'not', 'there', 'yet'))).toBe(true)
    expect(() => newKey(path.join(repo, 'keys'))).toThrow(/git repository/)
  })
})
