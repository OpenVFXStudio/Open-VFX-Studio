// Where a clip's own picture lies in the frame its effect pages draw (`ovs_picture` / `ovs.picture`): the preview's host
// fits a picture with `pictureRect`, the render's pump with ffmpeg's scale and pad, and both hand pages the rect of
// conformance/effects/picture.json (the Rust side: crates/ovs-render/tests/conformance_picture.rs, which checks ffmpeg
// against the same cases).
import { describe, expect, it } from 'vitest'
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { pictureRect } from '../src/effect-protocol'

const file = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../conformance/effects/picture.json')
type Case = { name: string; picture: [number, number]; frame: [number, number]; rect: [number, number, number, number] }
const cases = JSON.parse(fs.readFileSync(file, 'utf8')) as Case[]

describe('pictureRect', () => {
  it('gives every case of conformance/effects/picture.json the rect the render gives it', () => {
    expect(cases).toHaveLength(9)
    for (const c of cases) {
      const r = pictureRect({ w: c.picture[0], h: c.picture[1] }, c.frame[0], c.frame[1])
      expect([r.x, r.y, r.w, r.h], c.name).toEqual(c.rect)
    }
  })

  it('a picture of no size fills the frame', () => {
    expect(pictureRect({ w: 0, h: 0 }, 320, 180)).toEqual({ x: 0, y: 0, w: 320, h: 180 })
  })
})
