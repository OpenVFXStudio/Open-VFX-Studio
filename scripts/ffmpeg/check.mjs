#!/usr/bin/env node
// Checks a finished ffmpeg: is it the right one, can it do everything OVS asks of it, is the picture and sound right.
// Uses the processor only.
//
// node scripts/ffmpeg/check.mjs [--dir <folder with bin/>] [--allow-missing "<name>"]… [--against <other bin folder>] [--write-expected]
//   --against         also compares picture, sound and size with another ffmpeg
//   --speed           with --against: also how long both take; only on a quiet machine
//   --write-expected  notes what that folder's ffmpeg makes of samples/ (only after looking at the result)
import { spawnSync } from 'node:child_process'
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { HERE, NOT_FOR_RELEASE, missingFeatures, parseListing, recipe, recipeKey, sha256 } from './lib.mjs'

const args = process.argv.slice(2)
const all = (name) => args.flatMap((a, i) => (a === `--${name}` ? [args[i + 1]] : []))
const platform = `${process.platform}-${process.arch}`
const exe = process.platform === 'win32' ? '.exe' : ''
const dir = path.resolve(all('dir')[0] ?? path.join(HERE, '..', '..', '.cache', 'ffmpeg', platform))
const samples = path.join(HERE, 'samples')
const tmp = mkdtempSync(path.join(os.tmpdir(), 'ovs ffmpeg 확인 '))
// Only the system's own folders on the PATH: a DLL that is not beside the program would be missed here, not at somebody's home.
const env = { ...process.env, CUDA_VISIBLE_DEVICES: '-1' }
for (const k of Object.keys(env)) if (k.toLowerCase() === 'path') env[k] = process.platform === 'win32' ? path.join(process.env.SystemRoot ?? 'C:\\Windows', 'System32') : '/usr/bin:/bin'

const problems = []
let done = 0
const check = (name, ok, detail = '') => {
  done++
  if (!ok) problems.push(`${name}${detail ? `: ${detail}` : ''}`)
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}${detail ? `  (${detail})` : ''}`)
}
const program = (bin, name = 'ffmpeg') => (a, opts = {}) => {
  const r = spawnSync(path.join(bin, name + exe), a, { cwd: tmp, env, encoding: 'utf8', maxBuffer: 1 << 28, ...opts })
  return { ok: r.status === 0, out: r.stdout ?? '', err: `${r.stderr ?? ''}${r.error ?? ''}` }
}
const ff = program(path.join(dir, 'bin'))
const last = (r) => r.err.trim().split('\n').slice(-2).join(' ').slice(0, 300)

/** Frames as one hash each: the same picture in, the same hash out. Converted exactly: the quick way rounds differently with
 *  and without inline assembler, which Microsoft's compiler does not have. */
const frames = (run, input, pixFmt) => {
  const r = run(['-v', 'error', ...input, '-map', '0:v:0', '-fps_mode', 'passthrough', '-sws_flags', 'accurate_rnd+full_chroma_int+bitexact', '-pix_fmt', pixFmt, '-f', 'framemd5', '-'])
  return { ok: r.ok, err: last(r), list: r.out.split('\n').filter((l) => l && !l.startsWith('#')).map((l) => l.split(',').at(-1).trim()) }
}
const loudness = (run, input) => {
  const r = run(['-v', 'info', ...input, '-map', '0:a:0', '-af', 'volumedetect', '-f', 'null', '-'])
  return { ok: r.ok, n: Number([...r.err.matchAll(/n_samples: (\d+)/g)].at(-1)?.[1] ?? 0), db: Number([...r.err.matchAll(/mean_volume: (-?[\d.]+)/g)].at(-1)?.[1] ?? -99), err: last(r) }
}
const psnr = (run, a, b, fmt = 'yuv420p') => {
  const r = run(['-v', 'info', ...a, ...b, '-lavfi', `[0:v]settb=1/30,setpts=N,format=${fmt}[a];[1:v]settb=1/30,setpts=N,format=${fmt}[b];[a][b]psnr`, '-f', 'null', '-'])
  const m = r.err.match(/average:(inf|[\d.]+)/)
  return m ? (m[1] === 'inf' ? 999 : Number(m[1])) : 0
}

function identity() {
  const v = ff(['-version'])
  check('starts', v.ok, v.ok ? '' : last(v))
  const lines = v.out.split(/\r?\n/)
  check('version', lines[0]?.startsWith(`ffmpeg version ${recipe.build}`), lines[0])
  const conf = lines.find((l) => l.startsWith('configuration:')) ?? ''
  check('no gpl or nonfree part', conf !== '' && !/--enable-(gpl|nonfree|version3)/.test(conf))
  check('no folder of the building machine', !/[A-Za-z]:[\\/]|\/(home|Users|c)\//.test(conf), conf.length > 400 ? '' : conf)
  check('licence', /GNU Lesser General Public\s+License/.test(ff(['-L']).out))
  check('ffprobe starts', program(path.join(dir, 'bin'), 'ffprobe')(['-version']).ok)
  const file = path.join(dir, 'manifest.json')
  if (!existsSync(file)) return check('manifest.json', false, 'missing')
  const m = JSON.parse(readFileSync(file, 'utf8'))
  // One marked as not for release passes only where something may be missing, never in the workflow.
  const name = m.build === recipe.build || (all('allow-missing').length > 0 && m.build === NOT_FOR_RELEASE)
  check('manifest: build, recipe, system', name && m.recipe === recipeKey() && m.platform === platform, m.build)
  const wrong = Object.entries(m.files).filter(([f, h]) => !existsSync(path.join(dir, f)) || sha256(path.join(dir, f)) !== h)
  const extra = readdirSync(path.join(dir, 'bin')).filter((f) => !m.files[`bin/${f}`])
  check('manifest: every file and its hash', wrong.length === 0 && extra.length === 0, [...wrong.map((w) => w[0]), ...extra].join(' '))
}

function abilities() {
  const list = (what) => parseListing(ff(['-hide_banner', `-${what}`]).out)
  const bare = (what) => new Set(ff(['-hide_banner', `-${what}`]).out.split(/\r?\n/).map((l) => l.trim()))
  const have = { encoders: list('encoders'), decoders: list('decoders'), muxers: list('muxers'), demuxers: list('demuxers'), filters: list('filters'), pixFmts: list('pix_fmts'), bsfs: bare('bsfs'), protocols: bare('protocols'), hwaccels: bare('hwaccels') }
  const allowed = all('allow-missing')
  const missing = missingFeatures(platform, have).filter((m) => !allowed.includes(m))
  check('everything OVS uses is there', missing.length === 0, missing.join(', '))
  if (allowed.length) console.log(`     (allowed to be missing: ${allowed.join(', ')})`)
}

const picture = (extra = '') => ['-f', 'lavfi', '-i', `testsrc2=s=640x360:r=30:d=1${extra}`]

function roundTrips() {
  // Must come back exactly.
  for (const [name, file, fmt, enc, read = []] of [
    ['ffv1', 'a.mkv', 'yuv420p', ['-c:v', 'ffv1']],
    ['utvideo with alpha', 'b.mkv', 'gbrap', ['-c:v', 'utvideo']],
    ['png', 'c%03d.png', 'rgba', ['-c:v', 'png']],
    ['rawvideo', 'd.yuv', 'yuv420p', ['-c:v', 'rawvideo'], ['-f', 'rawvideo', '-pix_fmt', 'yuv420p', '-s', '640x360', '-r', '30']],
  ]) {
    const src = picture(`,format=${fmt}`)
    const r = ff(['-v', 'error', '-y', ...src, ...enc, '-pix_fmt', fmt, file])
    const a = frames(ff, src, fmt)
    const b = frames(ff, [...read, '-i', file], fmt)
    check(`${name}: the same picture back`, r.ok && a.list.length === 30 && a.list.join() === b.list.join(), r.ok ? `${b.list.length} frames` : last(r))
  }
  // Must come back close enough.
  const h264 = process.platform === 'win32' ? [['h264_mf', 'e.mp4', ['-c:v', 'h264_mf', '-b:v', '4M'], 33]] : process.platform === 'darwin' ? [['h264_videotoolbox', 'e.mp4', ['-c:v', 'h264_videotoolbox', '-b:v', '4M'], 33]] : []
  for (const [name, file, enc, least] of [
    ...h264,
    ['libvpx-vp9', 'f.webm', ['-c:v', 'libvpx-vp9', '-b:v', '2M', '-deadline', 'realtime', '-cpu-used', '8'], 32],
    ['libvpx', 'g.webm', ['-c:v', 'libvpx', '-b:v', '2M', '-deadline', 'realtime'], 30],
    ['mpeg4', 'h.mp4', ['-c:v', 'mpeg4', '-q:v', '3'], 33],
    ['prores_ks', 'i.mov', ['-c:v', 'prores_ks', '-profile:v', '4', '-pix_fmt', 'yuva444p10le'], 38],
    ['mjpeg', 'j%03d.jpg', ['-c:v', 'mjpeg', '-q:v', '3', '-pix_fmt', 'yuvj420p'], 33],
  ]) {
    const r = ff(['-v', 'error', '-y', ...picture(',format=yuv420p'), ...enc, file])
    const db = r.ok ? psnr(ff, ['-i', file], picture(',format=yuv420p')) : 0
    check(`${name}: picture`, db >= least, r.ok ? `${db.toFixed(1)} dB, at least ${least}` : last(r))
  }
  // Transparency through VP9, read back with libvpx as OVS does.
  const alpha = `color=red:s=320x180:r=30:d=0.5,format=yuva420p,geq=lum='lum(X,Y)':cb='cb(X,Y)':cr='cr(X,Y)':a='255*X/W'`
  const v = ff(['-v', 'error', '-y', '-f', 'lavfi', '-i', alpha, '-c:v', 'libvpx-vp9', '-pix_fmt', 'yuva420p', '-b:v', '2M', '-auto-alt-ref', '0', 'k.webm'])
  const g = ff(['-v', 'info', '-c:v', 'libvpx-vp9', '-i', 'k.webm', '-f', 'lavfi', '-i', alpha, '-lavfi', '[0:v]settb=1/30,setpts=N,alphaextract[a];[1:v]settb=1/30,setpts=N,alphaextract[b];[a][b]psnr', '-f', 'null', '-'])
  const db = Number(g.err.match(/average:([\d.]+)/)?.[1] ?? 0)
  check('libvpx-vp9: transparency', db > 35, v.ok ? `${db} dB` : last(v))
  // Sound.
  const tone = ['-f', 'lavfi', '-i', 'sine=440:r=48000:d=2,volume=6dB,aformat=channel_layouts=stereo']
  const want = loudness(ff, tone)
  for (const [name, file, enc] of [
    ['aac', 'l.m4a', ['-c:a', 'aac', '-b:a', '192k']],
    ['opus', 'm.webm', ['-c:a', 'opus', '-strict', 'experimental', '-b:a', '128k']],
    ['flac', 'n.flac', ['-c:a', 'flac']],
    ['pcm_s16le', 'o.wav', ['-c:a', 'pcm_s16le', '-rf64', 'auto']],
    ['pcm_s24le', 'p.wav', ['-c:a', 'pcm_s24le']],
    ['pcm_f32le', 'q.wav', ['-c:a', 'pcm_f32le']],
  ]) {
    const r = ff(['-v', 'error', '-y', ...tone, ...enc, file])
    const got = loudness(ff, ['-i', file])
    check(`${name}: sound`, r.ok && Math.abs(got.db - want.db) < 0.6 && Math.abs(got.n / want.n - 1) < 0.03, r.ok ? `${got.db} dB, ${want.db} in` : last(r))
  }
  // gif, captions with a font file, commands from a file.
  const gif = ff(['-v', 'error', '-y', ...picture(), '-vf', 'fps=10,scale=320:-2,split[a][b];[a]palettegen[p];[b][p]paletteuse', 'r.gif'])
  check('gif', gif.ok && frames(ff, ['-i', 'r.gif'], 'rgb24').list.length === 10, last(gif))
  const font = [process.env.OVS_FONT, 'C:/Windows/Fonts/malgun.ttf', '/System/Library/Fonts/AppleSDGothicNeo.ttc', '/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf'].find((f) => f && existsSync(f))
  if (font) {
    const text = `drawtext=fontfile='${font.replace(/\\/g, '/').replace(/:/g, '\\:')}':text='자막 Test':fontsize=48:fontcolor=white:x=20:y=20`
    writeFileSync(path.join(tmp, 'graph.txt'), `color=black:s=400x100:r=1:d=1,${text}[v]`)
    const d = ff(['-v', 'error', '-y', '-/filter_complex', 'graph.txt', '-map', '[v]', 'text.png'])
    const y = Number(ff(['-v', 'info', '-i', 'text.png', '-vf', 'signalstats,metadata=print', '-f', 'null', '-']).err.match(/YAVG=([\d.]+)/)?.[1] ?? 0)
    check('drawtext', d.ok && y > 20, d.ok ? `mean ${y}` : last(d))
  } else console.log('     no font here: drawtext not tried')
}

/** Files people import: the same picture as the build noted in expected.json. Sound decoders may round differently. */
function imports() {
  const file = path.join(samples, 'expected.json')
  const expected = existsSync(file) ? JSON.parse(readFileSync(file, 'utf8')) : {}
  const now = {}
  for (const name of readdirSync(samples).filter((f) => !f.endsWith('.json')).sort()) {
    const input = [...(name.includes('alpha') ? ['-c:v', 'libvpx-vp9'] : []), '-i', path.join(samples, name)]
    const entry = {}
    if (!/^(a\.|alac|ac3)/.test(name)) entry.frames = frames(ff, input, name.includes('alpha') ? 'yuva420p' : name.includes('10bit') ? 'yuv420p10le' : /^p\.|qtrle/.test(name) ? 'rgb24' : 'yuv420p').list
    if (/^(a\.|alac|ac3|wmv)/.test(name)) entry.sound = (({ n, db }) => ({ n, db }))(loudness(ff, input))
    now[name] = entry
    const e = expected[name]
    const picture = !entry.frames || (entry.frames.length > 0 && entry.frames.join() === e?.frames?.join())
    const sound = !entry.sound || (e?.sound && Math.abs(entry.sound.db - e.sound.db) <= 0.2 && Math.abs(entry.sound.n - e.sound.n) <= 4096)
    if (!args.includes('--write-expected')) check(`opens ${name}`, picture && sound, entry.sound ? `${entry.sound.db} dB` : `${entry.frames.length} frames`)
  }
  if (args.includes('--write-expected')) {
    writeFileSync(file, `${JSON.stringify(now, null, 1)}\n`)
    console.log(`noted ${Object.keys(now).length} samples: ${Object.entries(now).filter(([, e]) => e.frames?.length === 0 || e.sound?.n === 0).map(([n]) => `${n} is EMPTY`).join(', ') || 'all opened'}`)
  }
}

/** The new and another ffmpeg side by side: what OVS's pictures go through, how long it takes, how big it is. */
function against(other) {
  const old = program(path.resolve(other))
  const size = (d) => readdirSync(d).filter((f) => /\.dll$|^ff(mpeg|probe)(\.exe)?$/.test(f)).reduce((s, f) => s + statSync(path.join(d, f)).size, 0) / 1e6
  console.log(`\nsize: ${size(path.join(dir, 'bin')).toFixed(1)} MB, the other ${size(path.resolve(other)).toFixed(1)} MB`)
  const src = 'testsrc2=s=1280x720:r=30:d=2'
  for (const [name, graph] of Object.entries({
    'scale down': `${src},scale=640:-2:flags=bicubic,format=yuv420p`,
    'scale up': `${src},scale=1920:1080:flags=lanczos,format=yuv420p`,
    'rgb and back': `${src},format=gbrp,format=yuv420p`,
    overlay: `${src}[a];testsrc2=s=400x300:r=30:d=2,format=yuva420p,colorchannelmixer=aa=0.5[b];[a][b]overlay=100:50,format=yuv420p`,
    rotate: `${src},rotate=0.2,format=yuv420p`,
    blend: `${src}[a];gradients=s=1280x720:r=30:d=2:c0=red:c1=blue:seed=1:speed=0.00001,format=yuv420p[b];[a]format=yuv420p[c];[c][b]blend=all_mode=multiply`,
    'colour filters': `${src},format=gbrp,exposure=0.3,colortemperature=5000,curves=preset=lighter,huesaturation=saturation=0.2,vignette,format=yuv420p`,
    blur: `${src},gblur=sigma=6,format=yuv420p`,
    chromakey: `${src},chromakey=green:0.2:0.1,format=yuva420p`,
    noise: `${src},noise=alls=10:allf=t:all_seed=1,format=yuv420p`,
  })) {
    const one = (run, file) => run(['-v', 'error', '-y', '-lavfi', graph, '-c:v', 'ffv1', file])
    const a = one(ff, 'new.mkv')
    const b = one(old, 'old.mkv')
    const db = a.ok && b.ok ? psnr(old, ['-i', 'new.mkv'], ['-i', 'old.mkv'], graph.endsWith('yuva420p') ? 'yuva420p' : 'yuv420p') : 0
    check(`the same picture: ${name}`, db >= 45, a.ok && b.ok ? (db === 999 ? 'identical' : `${db.toFixed(1)} dB`) : last(a.ok ? b : a))
  }
  for (const [name, af] of Object.entries({ resample: 'aresample=44100', tempo: 'atempo=1.5', loudnorm: 'loudnorm=I=-16:TP=-1.5', equalizer: 'equalizer=f=1000:t=q:w=1:g=6,highshelf=g=-3:f=8000', compressor: 'acompressor=threshold=0.1:ratio=4', denoise: 'afftdn=nr=12' })) {
    const one = (run) => loudness(run, ['-f', 'lavfi', '-i', `aevalsrc='0.3*sin(440*2*PI*t)+0.1*sin(3000*2*PI*t)|0.2*sin(220*2*PI*t)':s=48000:d=3,${af}`])
    const [a, b] = [one(ff), one(old)]
    check(`the same sound: ${name}`, a.ok && b.ok && Math.abs(a.db - b.db) <= 0.1 && Math.abs(a.n - b.n) <= 2048, `${a.db} dB and ${b.db} dB`)
  }
  if (!args.includes('--speed')) return
  old(['-v', 'error', '-y', '-f', 'lavfi', '-i', 'testsrc2=s=1920x1080:r=30:d=6,noise=alls=12:allf=t:all_seed=1,format=yuv420p', '-c:v', 'h264_mf', '-b:v', '16M', 'big.mp4'])
  old(['-v', 'error', '-y', '-i', 'big.mp4', '-t', '4', '-c:v', 'libvpx-vp9', '-b:v', '6M', '-deadline', 'realtime', '-cpu-used', '8', '-row-mt', '1', 'big.webm'])
  old(['-v', 'error', '-y', '-i', 'big.mp4', '-t', '4', '-c:v', 'libsvtav1', '-preset', '12', '-crf', '35', 'av1.mp4'])
  const null_ = ['-f', 'null', '-']
  console.log('\nspeed, seconds (new / other), best of two')
  for (const [name, a] of Object.entries({
    'decode h264 1080p': ['-i', 'big.mp4', ...null_],
    'decode vp9': ['-c:v', 'libvpx-vp9', '-i', 'big.webm', ...null_],
    'decode av1': ['-c:v', 'libdav1d', '-i', 'av1.mp4', ...null_],
    'proxy: decode, scale to 540p, h264_mf': ['-i', 'big.mp4', '-vf', 'scale=-2:540', '-c:v', 'h264_mf', '-b:v', '2M', '-g', '15', '-y', 'x.mp4'],
    'scale 1080p to 4K': ['-i', 'big.mp4', '-t', '4', '-vf', 'scale=3840:2160', ...null_],
    'to rgb and back': ['-i', 'big.mp4', '-vf', 'format=gbrp,format=yuv420p', ...null_],
    'overlay with alpha': ['-i', 'big.mp4', '-f', 'lavfi', '-i', 'testsrc2=s=1920x1080:r=30:d=6,format=yuva420p,colorchannelmixer=aa=0.5', '-lavfi', '[0][1]overlay', ...null_],
    'blur': ['-i', 'big.mp4', '-t', '4', '-vf', 'gblur=sigma=8', ...null_],
    'vp9 with alpha, encode': ['-i', 'big.mp4', '-t', '3', '-vf', 'scale=-2:540,format=yuva420p', '-c:v', 'libvpx-vp9', '-b:v', '2M', '-deadline', 'realtime', '-cpu-used', '8', '-auto-alt-ref', '0', '-y', 'x.webm'],
    'utvideo, encode': ['-i', 'big.mp4', '-pix_fmt', 'gbrap', '-c:v', 'utvideo', '-y', 'x.mkv'],
    'loudnorm, 2 minutes': ['-f', 'lavfi', '-i', 'anoisesrc=d=120:a=0.2:seed=1:r=48000', '-af', 'loudnorm', ...null_],
  })) {
    const time = (run) => {
      let best = Infinity
      let ok = true
      for (let i = 0; i < 2; i++) {
        const t = process.hrtime.bigint()
        ok = run(['-v', 'error', ...a]).ok && ok
        best = Math.min(best, Number(process.hrtime.bigint() - t) / 1e9)
      }
      return ok ? best : NaN
    }
    const [n, o] = [time(ff), time(old)]
    console.log(`${name.padEnd(42)} ${n.toFixed(2)} / ${o.toFixed(2)}   ${(n / o).toFixed(2)}x`)
  }
  eachFilter(ff, old)
}

/** Every picture filter OVS uses, on 60 frames of 1080p: compilers differ most in filters without assembler. */
function eachFilter(ff, old) {
  for (const f of ['yuv420p', 'gbrp', 'rgba', 'yuva420p']) old(['-v', 'error', '-y', '-f', 'lavfi', '-i', 'testsrc2=s=1920x1080:r=30:d=0.5,noise=alls=12:allf=t:all_seed=1', '-pix_fmt', f, '-f', 'rawvideo', `${f}.raw`])
  const input = (f) => ['-stream_loop', '3', '-f', 'rawvideo', '-s', '1920x1080', '-r', '30', '-pix_fmt', f, '-i', `${f}.raw`]
  const yuv = ['crop=960:540', 'pad=2000:1200:10:10', 'hflip', 'vflip', 'negate', 'noise=alls=12:allf=t', 'vignette', 'rotate=0.1', 'huesaturation=hue=20', 'hue=h=20:s=1.2', 'gblur=sigma=2', 'gblur=sigma=20', 'erosion', 'dilation', 'drawbox=w=400:h=400:t=fill', 'fade=d=2', 'lut=y=negval', 'pixelize=w=16:h=16', 'tile=2x2', 'chromakey=green', 'colorspace=all=bt709:iall=bt601-6-625']
  const rgb = ['colorchannelmixer=rr=0.9:rg=0.1', 'colorlevels=rimin=0.05', 'colortemperature=temperature=5000', 'curves=all=0/0 0.5/0.6 1/1', 'exposure=exposure=0.3', 'vibrance=intensity=0.4', 'lutrgb=r=negval', 'huesaturation=hue=20', 'despill', 'shuffleplanes=1:0:2', 'format=yuv420p', 'format=rgba', 'scale=960:540', 'gblur=sigma=8']
  const alpha = ['premultiply=inplace=1', 'unpremultiply=inplace=1', 'alphaextract']
  const list = [
    ...yuv.map((f) => ['yuv420p', f]), ...rgb.map((f) => ['gbrp', f]), ...alpha.map((f) => ['yuva420p', f]),
    ['rgba', 'colorchannelmixer=aa=0.5'], ['rgba', 'despill'], ['rgba', 'chromakey=green'], ['rgba', 'format=yuva420p'],
    ['yuv420p', '[0]split[a][b];[a][b]blend=all_mode=screen'], ['gbrp', '[0]split[a][b];[a][b]blend=all_mode=softlight'],
    ['yuva420p', '[0]split[a][b];[a][b]overlay'], ['yuva420p', '[0]split[a][b];[b]alphaextract[c];[a][c]alphamerge'], ['gbrp', '[0]split=3[a][b][c];[a][b][c]maskedmerge'],
  ]
  const slow = []
  for (const [fmt, graph] of list) {
    const time = (run) => Math.min(...[0, 1].map(() => {
      const r = run(['-v', 'info', '-benchmark', ...input(fmt), '-lavfi', graph, '-f', 'null', '-'])
      return r.ok ? Number(/rtime=([\d.]+)s/.exec(r.err)?.[1] ?? NaN) : NaN
    }))
    const [n, o] = [time(ff), time(old)]
    if (!(n / o <= 1.3) && !(n - o < 0.03)) slow.push(`${`${fmt} ${graph}`.padEnd(70)} ${n.toFixed(2)} / ${o.toFixed(2)}   ${(n / o).toFixed(2)}x`)
  }
  console.log(`\n${list.length} picture filters on their own, 60 frames of 1080p; more than 1.3 times as long (new / other):\n${slow.join('\n') || 'none'}`)
}

try {
  if (!args.includes('--write-expected')) {
    identity()
    abilities()
    roundTrips()
  }
  imports()
  for (const other of all('against')) against(other)
} finally {
  rmSync(tmp, { recursive: true, force: true })
}
console.log(problems.length ? `\n${problems.length} of ${done} FAILED:\n- ${problems.join('\n- ')}` : `\nall ${done} checks passed`)
process.exit(problems.length ? 1 : 0)
