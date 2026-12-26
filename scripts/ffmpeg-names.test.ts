import { readdirSync, readFileSync } from 'node:fs'
import path from 'node:path'
import { describe, expect, it } from 'vitest'
// @ts-expect-error plain .mjs without types
import { lacking, namedIn } from './ffmpeg-names.mjs'

const root = path.join(import.meta.dirname, '..')
const python = (dir: string): string[] =>
  readdirSync(path.join(root, dir), { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? python(`${dir}/${e.name}`) : e.name.endsWith('.py') ? [`${dir}/${e.name}`] : []))
const read = (file: string) => readFileSync(path.join(root, file), 'utf8')
const call = (args: string) => `run([ffmpeg(), ${args}])`

describe('what Python asks ffmpeg for', () => {
  // The collection's adapters are looked at where it is checked and signed: checkEntry in collection.mjs.
  it.each([...python('engine/ovs_engine'), ...python('recipes')])('%s asks for nothing OVS\'s own build lacks', (file) => {
    // The encoders of the cards are tried one after the other, with mpeg4 last.
    const tries = /\/(generic|util)\.py$/.test(file) ? ['h264_videotoolbox', 'h264_nvenc', 'h264_qsv', 'h264_amf', 'h264_mf', 'libopenh264'] : []
    if (tries.length) expect([...namedIn(read(file)).encoder].filter((e) => tries.includes(e) || e === 'mpeg4').at(-1)).toBe('mpeg4')
    expect(lacking(read(file), { tries })).toEqual([])
  })

  it('finds each kind, and which side of -i it is on', () => {
    const found = namedIn(call(`"-f", "rawvideo", "-c:v", "dvd", "-i", path, "-vf", f"scale={w}:{h}:flags=bilinear,[a]fps=3[b];hflip", "-pix_fmt", "rgb24", "-bsf:v", f"h264_metadata={x}", '-c:a', 'flac', "-f", "wav", "-"`))
    expect(Object.fromEntries(Object.entries(found).map(([k, v]) => [k, [...(v as Set<string>)]]))).toEqual({
      encoder: ['flac'], decoder: ['dvd'], muxer: ['wav'], demuxer: ['rawvideo'], filter: ['scale', 'fps', 'hflip'], bsf: ['h264_metadata'], pixFmt: ['rgb24'], unclear: [],
    })
  })

  it('says what is missing, or cannot be read', () => {
    expect(lacking(call('"-i", p, "-c:v", "ppm", "-f", "image2pipe", "-"'))).toEqual(['encoder ppm'])
    expect(lacking(call('"-i", p, "-c:v", "libx264", "-f", "avi", "-pix_fmt", "yuv411p", "-vf", "eq=gamma=2,scale=2:2", "-"'))).toEqual(['encoder libx264', 'muxer avi', 'filter eq', 'pixel format yuv411p'])
    expect(lacking(call('"-c:v", codec, "-i", p, "-"'))).toEqual(['-c:v whose name is not written beside it'])
    expect(lacking(`LOOK = "scale=2:2,zscale=t=linear"\n${call('"-i", p, "-vf", LOOK')}`)).toEqual(['filter zscale'])
  })

  it('leaves alone what is no call: comments, other strings, a program without ffmpeg', () => {
    expect(lacking(`# ffmpeg "-c:v", "ppm"\nprobe("stream=width,height:format=duration")\n${call('"-i", p, "-c", "copy"')}`)).toEqual([])
    expect(lacking('run(["-f", "ppm"])')).toEqual([])
  })
})
