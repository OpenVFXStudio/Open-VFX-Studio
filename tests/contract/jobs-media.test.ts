import { existsSync, readFileSync } from 'node:fs'
import path from 'node:path'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import { cleanupTmp, createProject, hasFfmpeg, hasFfprobe, hasH264Encoder, human, skipUnless, itemsOf, makeMedia, probeDuration, probeSize, startBinaryCore, tmpDir, TRANSFORM, until, type BinaryCore } from './harness.js'

let core: BinaryCore

beforeAll(async () => {
  core = await startBinaryCore()
})
afterAll(async () => {
  await core.stop()
  cleanupTmp()
})

const jobsOf = async () => (await core.api('GET', '/api/jobs')).json.jobs as any[]
const settled = (j: any) => j.state === 'done' || j.state === 'failed' || j.state === 'cancelled'
async function allJobsSettled(): Promise<any[]> {
  return until('all jobs to finish', async () => {
    const js = await jobsOf()
    return js.every(settled) ? js : false
  }, 120_000)
}

// The cases below build on each other on purpose (one core, one project): import -> jobs on those assets -> a clip of
// the imported mp4 -> render / export of that timeline. `{ concurrent: false, shuffle: false }` pins that order
// explicitly; each case says what it relies on. Run the whole block, not a single case.
describe.skipIf(skipUnless(hasFfmpeg))('media: import, jobs, frames', { concurrent: false, shuffle: false }, () => {
  let proj: Awaited<ReturnType<typeof createProject>>
  let assets: any[]
  let media: ReturnType<typeof makeMedia>

  beforeAll(async () => {
    proj = await createProject(core, { name: 'Media', width: 640, height: 360 })
    // Sources live outside the project, in a folder with spaces and Korean characters.
    media = makeMedia(path.join(await tmpDir(), '내 영상 프로젝트'))
  })

  it('imports a PNG, a WAV and an mp4 (paths with Korean and spaces) and returns assets', async () => {
    const r = await core.api('POST', '/api/import', { paths: [media.png, media.wav, media.mp4], actor: human })
    expect(r.status).toBe(200)
    assets = r.json.assets
    expect(assets.map((a) => a.kind)).toEqual(['image', 'audio', 'video'])
    expect(assets.map((a) => a.path)).toEqual([media.png, media.wav, media.mp4]) // outside the project: absolute
    const [png, wav, mp4] = assets
    expect(png).toMatchObject({ width: 320, height: 180, hasAudio: false })
    expect(wav).toMatchObject({ hasAudio: true })
    expect(wav.durationFrames).toBe(60)
    expect(mp4).toMatchObject({ width: 320, height: 180, hasAudio: true, vfr: false, durationFrames: 60 })
    const p = (await core.api('GET', '/api/project')).json.project
    expect(Object.keys(p.assets)).toEqual(expect.arrayContaining(assets.map((a) => a.id)))
    expect((await core.api('POST', '/api/import', { paths: [path.join(proj.dir, 'nope.mp4')] })).status).toBe(400)
    expect((await core.api('POST', '/api/import', { paths: [] })).json).toEqual({ assets: [] })
  })

  it('stores a file imported from inside the project as a project-relative path', async () => {
    const { copyFileSync, mkdirSync } = await import('node:fs')
    mkdirSync(path.join(proj.dir, 'media'), { recursive: true })
    const inside = path.join(proj.dir, 'media', '바 clip.mp4')
    copyFileSync(media.mp4, inside)
    const r = await core.api('POST', '/api/import', { paths: [inside] })
    expect(r.json.assets[0].path).toBe('media/바 clip.mp4')
  })

  // Relies on: the two imports above. The proxy job encodes H.264, so it needs an allowed encoder.
  it.skipIf(skipUnless(hasH264Encoder))('runs proxy, thumbs and waveform jobs to completion and records their results on the assets', async () => {
    const js = await allJobsSettled()
    expect(js.filter((j) => j.state !== 'done')).toEqual([])
    const kinds = js.map((j) => j.kind)
    expect(kinds.filter((k) => k === 'proxy')).toHaveLength(2) // two videos imported so far
    expect(kinds).toContain('thumbs')
    expect(kinds).toContain('waveform')
    expect(js.find((j) => j.kind === 'proxy').gpu).toBe(true)
    const mp4 = assets[2]
    const p = (await core.api('GET', '/api/project')).json.project
    expect(p.assets[mp4.id].proxy).toBe(`cache/proxies/${mp4.id}.mp4`)
    expect(existsSync(path.join(proj.dir, p.assets[mp4.id].proxy))).toBe(true)
    expect(p.assets[mp4.id].meta.thumbs).toBe(`cache/thumbs/${mp4.id}.jpg`)
    expect(p.assets[mp4.id].meta.waveform).toBe(`cache/waveforms/${mp4.id}.json`)
    expect(existsSync(path.join(proj.dir, p.assets[mp4.id].meta.waveform))).toBe(true)
    expect(p.assets[assets[1].id].meta.waveform).toBe(`cache/waveforms/${assets[1].id}.json`)
    // The proxy is served by id with the media token.
    const viaId = await core.media(`/media/asset/${mp4.id}?variant=proxy`)
    expect(viaId.status).toBe(200)
    expect(viaId.headers['content-type']).toBe('video/mp4')
  })

  // Relies on: the jobs started by the imports above.
  it('GET /api/jobs/:id returns one job with state, progress and log; 404 for unknown', async () => {
    // Not simply the newest: that one may still run on a slower computer.
    const first = await until('a finished job', async () => (await jobsOf()).find((j) => j.state === 'done'))
    const r = await core.api('GET', `/api/jobs/${first.id}`)
    expect(r.status).toBe(200)
    expect(r.json).toMatchObject({ id: first.id, kind: first.kind, label: expect.any(String), state: 'done', progress: 1, error: null, log: expect.any(Array), createdAt: expect.any(Number), endedAt: expect.any(Number) })
    const missing = await core.api('GET', '/api/jobs/nope')
    expect(missing.status).toBe(404)
    expect(missing.json.error.code).toBe('NotFound')
    expect((await core.api('POST', '/api/jobs/nope/cancel')).status).toBe(404)
  })

  // Relies on: the imported mp4 (assets[2]). Leaves clip f1 on the timeline for the render / export cases.
  it('GET /api/frame returns a PNG of the composited frame', async () => {
    const mp4 = assets[2]
    const add = await core.api('POST', '/api/ops', {
      actor: human,
      ops: [{ op: 'addItem', sequence: proj.seqId, track: proj.v1, item: { id: 'f1', type: 'clip', start: 0, asset: mp4.id, in: 0, out: 60, volumeDb: 0, transform: { ...TRANSFORM } } }],
    })
    expect(add.status).toBe(200)
    const f = await core.api('GET', `/api/frame?sequence=${proj.seqId}&at=10`)
    expect(f.status).toBe(200)
    expect(f.headers['content-type']).toBe('image/png')
    expect(f.body.subarray(1, 4).toString()).toBe('PNG')
    const small = await core.api('GET', `/api/frame?at=10&width=160`)
    expect(small.status).toBe(200)
    expect(small.body.readUInt32BE(16)).toBe(160) // PNG IHDR width
    expect((await core.api('GET', '/api/frame?at=-1')).status).toBe(400)
    expect((await core.api('GET', '/api/frame?sequence=nope&at=0')).status).toBe(404)
  })

  describe.skipIf(skipUnless(hasH264Encoder, hasFfprobe))('render', () => {
    it('renders an MP4 whose duration matches the timeline', async () => {
      const job = await core.api('POST', '/api/render', { preset: 'youtube', outFile: 'out/final.mp4' })
      expect(job.status).toBe(200)
      expect(job.json).toMatchObject({ kind: 'render', gpu: true, label: expect.stringContaining('final.mp4') })
      const done = await until('the render job', async () => {
        const j = (await core.api('GET', `/api/jobs/${job.json.id}`)).json
        if (j.state === 'failed' || j.state === 'cancelled') throw new Error(`render ${j.state}: ${j.error}\n${j.log.join('\n')}`)
        return j.state === 'done' ? j : false
      }, 180_000)
      expect(done.progress).toBe(1)
      const out = path.join(proj.dir, 'out', 'final.mp4')
      expect(done.result).toMatchObject({ outFile: out, chunks: expect.any(Number) })
      expect(existsSync(out)).toBe(true)
      expect(Math.abs(probeDuration(out) - 2)).toBeLessThan(0.2)
      expect((await core.api('POST', '/api/render', { preset: 'nope', outFile: 'x.mp4' })).status).toBe(400)
      expect((await core.api('POST', '/api/render', { sequence: 'nope', outFile: 'x.mp4' })).status).toBe(404)
    }, 200_000)

    it('renders a timeline of another shape in that shape when no preset is named', async () => {
      const made = await core.api('POST', '/api/timelines', { do: 'duplicate', width: 360, height: 640, actor: human })
      expect(made.status).toBe(200)
      const job = await core.api('POST', '/api/render', { outFile: 'out/tall.mp4' })
      expect(job.status).toBe(200)
      await until('the render job', async () => {
        const j = (await core.api('GET', `/api/jobs/${job.json.id}`)).json
        if (j.state === 'failed' || j.state === 'cancelled') throw new Error(`render ${j.state}: ${j.error}`)
        return j.state === 'done'
      }, 180_000)
      expect(probeSize(path.join(proj.dir, 'out', 'tall.mp4'))).toBe('360,640')
      expect((await core.api('POST', '/api/timelines', { do: 'open', timeline: proj.seqId, actor: human })).status).toBe(200)
    }, 200_000)

    it('cancels a queued render job', async () => {
      // A long timeline (4 min of the 2 s clip) so the first render cannot finish before it is cancelled.
      const mp4 = assets[2]
      const extra = Array.from({ length: 120 }, (_, k) => ({ op: 'addItem', sequence: proj.seqId, track: proj.v1, item: { id: `long${k}`, type: 'clip', start: 60 * (k + 1), asset: mp4.id, in: 0, out: 60, volumeDb: 0, transform: { ...TRANSFORM } } }))
      expect((await core.api('POST', '/api/ops', { actor: human, ops: extra })).status).toBe(200)
      try {
        const a = (await core.api('POST', '/api/render', { preset: 'youtube', outFile: 'out/c1.mp4' })).json
        const b = (await core.api('POST', '/api/render', { preset: 'youtube', outFile: 'out/c2.mp4' })).json
        const c = (await core.api('POST', '/api/render', { preset: 'youtube', outFile: 'out/c3.mp4' })).json
        // Cancel at once: the running one first, then the queued ones.
        expect((await core.api('POST', `/api/jobs/${a.id}/cancel`)).status).toBe(200)
        const cancel = await core.api('POST', `/api/jobs/${c.id}/cancel`)
        expect(cancel.status).toBe(200)
        expect(cancel.json.id).toBe(c.id)
        await core.api('POST', `/api/jobs/${b.id}/cancel`)
        const js = await allJobsSettled()
        for (const j of [a, b, c]) expect(js.find((x) => x.id === j.id).state, j.label).toBe('cancelled')
        expect(existsSync(path.join(proj.dir, 'out', 'c3.mp4'))).toBe(false)
      } finally {
        const del = extra.map((o) => ({ op: 'deleteItem', sequence: proj.seqId, item: o.item.id }))
        expect((await core.api('POST', '/api/ops', { actor: human, ops: del })).status).toBe(200)
      }
    }, 120_000)
  })

  // Export needs no encoder (OTIO is JSON). Relies on: clip f1 from the frame case.
  describe('export', () => {
    it('exports OTIO to a file and never overwrites an existing one', async () => {
      const out = path.join(await tmpDir(), '내 출력', 'cut.otio')
      const job = await core.api('POST', '/api/export-otio', { path: out })
      expect(job.status).toBe(200)
      expect(job.json.kind).toBe('export-otio')
      const done = await until('the export job', async () => {
        const j = (await core.api('GET', `/api/jobs/${job.json.id}`)).json
        if (j.state === 'failed') throw new Error(`export failed: ${j.error}`)
        return j.state === 'done' ? j : false
      }, 120_000)
      expect(done.result).toBe(out)
      const doc = JSON.parse(readFileSync(out, 'utf8'))
      expect(doc.OTIO_SCHEMA).toMatch(/^Timeline\.1/)
      const again = await core.api('POST', '/api/export-otio', { path: out })
      const second = await until('the second export', async () => {
        const j = (await core.api('GET', `/api/jobs/${again.json.id}`)).json
        return j.state === 'done' ? j : j.state === 'failed' ? Promise.reject(new Error(j.error)) : false
      }, 120_000)
      expect(second.result).toBe(out.replace(/\.otio$/, '-2.otio'))
      expect(existsSync(second.result)).toBe(true)
      expect(itemsOf((await core.api('GET', `/api/sequence/${proj.seqId}`)).json).length).toBe(1)
    }, 150_000)
  })
})
