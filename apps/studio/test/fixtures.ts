// Shared fixtures for the preview/panel tests: a 1920x1080 @30 project with two overlapping clips and a scene.
import { createProject, type Project, type Sequence } from '@ovs/project'

const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
const asset = (id: string, path: string, proxy: string | null, w = 1920, h = 1080, hasAudio = true) => ({
  id, path, kind: 'video' as const, durationFrames: 900, srcFps: 30, width: w, height: h, hasAudio, vfr: false, proxy, meta: {},
})

export function buildFixture(): { project: Project; sequences: Map<string, Sequence>; seqId: string } {
  const p = createProject('Fx')
  const base = p.sequence
  const track = (id: string, kind: 'video' | 'audio' | 'caption', items: unknown[]) => ({ id, kind, name: id, muted: false, items })
  const seq = {
    ...base,
    tracks: [
      track('t1', 'video', [{ id: 'clipA', type: 'clip', start: 0, version: 1, asset: 'a', in: 0, out: 300, volumeDb: 0, transform: T }]),
      track('t2', 'video', [
        { id: 'clipB', type: 'clip', start: 100, version: 1, asset: 'b', in: 30, out: 330, volumeDb: -6, transform: { ...T, scale: 0.5, x: 480, y: -270 } },
      ]),
      track('t3', 'video', [{ id: 'scene1', type: 'scene', start: 50, version: 1, src: 'scenes/title.tsx', duration: 200, props: { title: 'Hi' }, transform: T }]),
      track('t4', 'caption', [{ id: 'cap1', type: 'caption', start: 120, version: 1, duration: 60, text: 'Hello', style: 'default' }]),
    ],
  } as unknown as Sequence
  const project = {
    ...p.project,
    assets: { a: asset('a', 'media/a.mp4', 'cache/proxies/a.mp4'), b: asset('b', 'media/한 글.mp4', null, 1080, 1920) },
  } as unknown as Project
  return { project, sequences: new Map([[seq.id, seq]]), seqId: seq.id }
}
