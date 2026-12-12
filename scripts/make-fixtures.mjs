// Generates tiny media fixtures into tests/fixtures/ (git-ignored). Needs OVS_FFMPEG or ffmpeg on PATH.
import { execFileSync } from 'node:child_process'
import { copyFileSync, mkdirSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const out = path.join(root, 'tests', 'fixtures')
const ffmpeg = process.env.OVS_FFMPEG || 'ffmpeg'
mkdirSync(out, { recursive: true })

const run = (args) => execFileSync(ffmpeg, ['-y', '-hide_banner', '-loglevel', 'error', ...args], { stdio: 'inherit' })
const x264ish = ['-c:v', 'mpeg4', '-q:v', '5'] // fixtures only; never a GPL encoder choice in product code

const bars = path.join(out, 'bars-5s.mp4')
run([
  '-f', 'lavfi', '-i', 'testsrc2=size=1280x720:rate=30:duration=5',
  '-f', 'lavfi', '-i', 'sine=frequency=440:sample_rate=48000:duration=5',
  ...x264ish, '-pix_fmt', 'yuv420p', '-c:a', 'aac', '-b:a', '128k', '-shortest', bars,
])

run(['-f', 'lavfi', '-i', 'sine=frequency=440:sample_rate=48000:duration=3', '-af', 'volume=5', '-c:a', 'pcm_s16le', path.join(out, 'tone-3s.wav')])

run([
  '-f', 'lavfi', '-i', 'testsrc2=size=640x360:rate=30:duration=4',
  '-vf', "setpts='(N/30+0.01*sin(N))/TB'", '-fps_mode', 'vfr', ...x264ish, '-pix_fmt', 'yuv420p',
  path.join(out, 'vfr-4s.mp4'),
])

const kdir = path.join(out, '테스트 폴더 (1)')
mkdirSync(kdir, { recursive: true })
copyFileSync(bars, path.join(kdir, '클립 1.mp4'))
console.log('fixtures written to', out)
