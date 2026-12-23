// Every list of ops the studio builds must be one the core takes: "Add video track" once showed the track, was refused,
// and the track went away again.
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { describe, expect, it } from 'vitest'
import * as P from '@ovs/project'
import type { Asset, CaptionItem, ClipItem, Op, Sequence, Track } from '@ovs/project'
import { addBlurOps } from '../src/blur'
import { pasteOps } from '../src/colour/edit'
import { dropOps } from '../src/dropFiles'
import { addToTimelineOps } from '../src/media'
import { folderOps } from '../src/mediaLibrary'
import { speedOps } from '../src/panels/SpeedSection'
import { masterOps, trackFaderOps } from '../src/sound/faders'
import { planDragTo } from '../src/timeline/dragPlan'
import { acrossPlan, deletePlan, splitPlan } from '../src/timeline/edits'
import { deleteOps, splitOps } from '../src/timeline/interactions'
import { changeCutOps, fadeOps, jointsOf, putCutOps } from '../src/timeline/cuts'
import { addTrackOps, groupWithOps, moveTrackOps, setTracks } from '../src/timeline/trackEdits'
import { loudnessOps } from '../src/sound/reading'
import { toneOnTrackOps } from '../src/sound/SoundSections'
import { HUMAN } from '../src/store'
import { addLinePlan } from '../src/words/addLine'
import { lookPlan } from '../src/words/look'
import { addTextOps } from '../src/words/templates'
import { inShape, SHAPES } from '../src/workspace/projectSize'
import { joinLine, linesOf, replaceIn, retime, setText, splitLine } from '../src/words/lines'
import { INTERNAL_OPS, PLACE_FIELDS, refused } from './publicOps'

const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
const clip = (id: string, start: number, o: Partial<ClipItem> = {}): ClipItem => ({ id, type: 'clip', start, version: 1, asset: 'a', in: 100, out: 200, volumeDb: 0, transform: T, ...o })
const track = (id: string, kind: Track['kind'], items: Track['items'], o: Partial<Track> = {}): Track => ({ id, kind, name: id, muted: false, items, ...o })
const asset = { id: 'a', path: 'a.mp4', kind: 'video', durationFrames: 900, srcFps: 30, width: 16, height: 9, hasAudio: true, vfr: false, proxy: null, meta: {} } as Asset
const sound = { ...asset, id: 'm', path: 'm.wav', kind: 'audio' } as Asset
const cc = { id: 'c', type: 'caption', start: 0, version: 1, duration: 100, text: 'Hi' } as CaptionItem
/** Pictures, sound and captions with something on each, and the captions in the middle and at the end of the file. */
const PICTURE = { fps: 30, width: 1920, height: 1080 }
const seq: Sequence = {
  ...P.createProject('T').sequence,
  id: 's',
  tracks: [
    track('V1', 'video', [clip('p', 0, { link: 'l' }), clip('q', 100), clip('r', 300)]),
    track('V2', 'video', [clip('o', 0)]),
    track('A1', 'audio', [clip('x', 0, { link: 'l' }), clip('y', 150)]),
    track('CC', 'caption', [cc]),
  ],
}
const [v1, v2, a1] = seq.tracks as [Track, Track, Track]
const q = v1.items[1] as ClipItem
const src = { sourceFrames: () => 900 }
const drag = (mode: 'move' | 'trim' | 'slip', id: string, o: object) => {
  const i = seq.tracks.findIndex((t) => t.items.some((x) => x.id === id))
  return planDragTo(
    seq,
    { mode, item: seq.tracks[i]!.items.find((x) => x.id === id)!, track: i, edge: 'end', ids: [id], alone: true },
    { frames: 20, pointer: 20, track: i, points: [], within: 0, ripple: true, magnet: false, linking: true, ...src, ...o },
  ).ops
}

/** The same, with a second caption line after the first. */
const two: Sequence = { ...seq, tracks: [v1, v2, a1, track('CC', 'caption', [{ ...cc, text: 'Hi there' }, { ...cc, id: 'c2', start: 120, duration: 30 }])] }
const line = () => linesOf(two.tracks, null)[0]!
const withCut: Sequence = { ...seq, tracks: seq.tracks.map((t) => (t === v1 ? { ...t, items: t.items.map((i) => (i.id === 'p' ? { ...(i as ClipItem), transition: { to: 'q', kind: 'dip', length: 30, align: 'end', sound: false } } : i)) } : t)) }

const place = (mode: P.PlaceMode) =>
  P.placeClip({ project: { ...P.createProject('T').project, assets: { a: asset } }, sequences: new Map([['s', seq]]) }, 's', 'V1', { type: 'clip', start: 50, asset: 'a', in: 0, out: 90, volumeDb: 0, transform: T }, mode).ops

const BUILT: Record<string, () => Op[]> = {
  'add a video track beside one': () => addTrackOps('s', seq.tracks, 'video', 0),
  'add a video track at the end': () => addTrackOps('s', seq.tracks, 'video', 2),
  'the loudness of the export': () => [...loudnessOps(-23), ...loudnessOps(null)],
  'add a sound track': () => addTrackOps('s', seq.tracks, 'audio', 0),
  'add a caption track': () => addTrackOps('s', seq.tracks, 'caption', 0),
  'move a track': () => moveTrackOps('s', seq.tracks, 0, -1),
  'group tracks': () => groupWithOps('s', seq.tracks, 0, -1, 'G'),
  'the same voice settings on a track': () => {
    const items = [clip('x', 0, { sound: { low: 3, denoise: 0.5 } }), clip('y', 100)]
    return toneOnTrackOps({ project: { assets: { a: asset } } as unknown as P.Project, sequence: seq, track: track('A1', 'audio', items), item: items[0]! })
  },
  'set tracks': () => setTracks('s', ['V1'], { muted: true }),
  'a clip across to a new sound track': () => acrossPlan({ ...seq, tracks: [v1, a1, seq.tracks[3]!] }, q, 120, 1).ops,
  'a clip across to a new video track': () => acrossPlan(seq, a1.items[1]!, 0, 1).ops,
  'media to a new video track': () => addToTimelineOps(seq, asset, 30, { at: 0 }),
  'media to a new sound track': () => addToTimelineOps(seq, sound, 30, { at: 0 }),
  'files into a new media folder': () => folderOps.make('b1', 'Music', ['a', 'm']),
  'a file out of its folder': () => folderOps.put(['a'], null),
  'a media folder renamed and removed': () => [...folderOps.make('b1', 'Music', []), ...folderOps.rename('b1', 'Songs'), ...folderOps.remove('b1')],
  'files dropped': () => dropOps(seq, [asset, sound, asset], 30, { at: 0 }),
  'a blur on a new track': () => addBlurOps('s', [{ ...v1 }, { ...v2, items: [clip('o', 0)] }, a1, seq.tracks[3]!], { start: 0, duration: 50 }, { x: 0, y: 0, w: 5, h: 5 }, 'blur', 'Blur').ops,
  'a copied colour': () => pasteOps({ ...seq, tracks: [{ ...v1, items: v1.items.map((i) => ({ ...i, color: { saturation: 0.2, curveR: [[0, 0.1], [1, 1]] } }) as ClipItem) }, ...seq.tracks.slice(1)] }, ['p', 'q'], { gainR: 0.2, curve: [[0, 0], [0.5, 0.6], [1, 1]], lut: 'luts/a.cube' }, () => true),
  'a speed': () => speedOps(seq, q, 0.5),
  'a drag that needs a new track': () => drag('move', 'p', { frames: 90, track: 1 }),
  'a drag past the top track': () => drag('move', 'p', { beyond: true }),
  'a drag past the last sound track': () => drag('move', 'x', { beyond: true }),
  'a trim': () => drag('trim', 'q', {}),
  'a slip': () => drag('slip', 'q', {}),
  split: () => splitOps('s', seq.tracks, ['q'], 150),
  'split plan': () => splitPlan(seq, ['p'], 50).ops,
  delete: () => deleteOps('s', seq.tracks, ['q']),
  'delete plan': () => deletePlan(seq, ['q']).ops,
  'move items': () => P.moveItems(seq, ['p', 'q'], { delta: 10, trackDelta: 1 }).ops,
  'reorder an item': () => P.reorderItem(seq, 'q', 0).ops,
  'close a gap': () => P.closeGap(seq, 'V1', 250).ops,
  'insert a gap': () => P.insertGap(seq, 100, 30).ops,
  paste: () => P.pasteItems(seq, P.copyItems(seq, ['p', 'q', 'x']), 0).ops,
  duplicate: () => P.duplicateItems(seq, ['p', 'q']).ops,
  'a part of a file': () => [{ op: 'setAsset', asset: 'a', patch: { marks: { in: 1, out: 2.5 } } }],
  'insert a file': () => place('insert'),
  'overwrite with a file': () => place('overwrite'),
  'detach sound': () => P.detachAudio(seq, ['q'], () => true).ops,
  link: () => P.linkItems(seq, ['q', 'y']).ops,
  unlink: () => P.unlinkItems(seq, ['p']).ops,
  'a track fader': () => trackFaderOps('s', 'A1', { volumeDb: -6 }),
  'the master': () => masterOps('s', -3),
  'another size': () => [{ op: 'setProject', patch: inShape(SHAPES[1], { width: 1920, height: 1080 }) }],
  'a caption line': () => (addLinePlan(seq, null, 200, PICTURE) as { ops: Op[] }).ops,
  'a caption line on a new track': () => (addLinePlan({ ...seq, tracks: [v1, v2, a1] }, null, 200, PICTURE) as { ops: Op[] }).ops,
  'caption words': () => setText(two, line(), 'Hello').ops,
  'caption times': () => retime(two, line(), 10, 60).ops,
  'split a caption': () => splitLine(two, line(), 2, 'half')!.ops,
  'join captions': () => joinLine(two, line()).ops,
  'cut from the video': () => P.cutRanges({ project: { ...P.createProject('T').project, assets: { a: asset } }, sequences: new Map([['s', two]]) }, 's', [{ start: 20, end: 60 }]).ops,
  'the look of a caption track': () => lookPlan(two, [line()], 'track', (l) => ({ ...l, size: 60 })).ops,
  'the look of a caption': () => lookPlan(two, [line()], 'lines', (l) => ({ ...l, size: 60 })).ops,
  'a title on a new track': () => addTextOps(seq, { src: 'scenes/text-plain.html', props: { text: 'Hi' }, start: 0, duration: 90 }, 'V3').ops,
  'replace in captions': () => replaceIn(two, linesOf(two.tracks, null), { text: 'h', exact: false }, 'J').ops,
  'a transition': () => putCutOps(seq, jointsOf(v1), { kind: 'push', settings: { direction: 'up' } }, 30, true),
  'a changed transition': () => changeCutOps(withCut, ['p'], { kind: 'wipe', length: 20, align: 'center', sound: true, settings: {} }, true),
  'no transition': () => changeCutOps(withCut, ['p'], null, true),
  'a fade, picture and sound': () => fadeOps(seq, 'p', 'start', 25, true),
  'no fade': () => fadeOps({ ...seq, tracks: [{ ...v1, items: [{ ...(v1.items[0] as ClipItem), fadeIn: 9 }] }] }, 'p', 'start', 0, true),
}

describe('what the studio sends', () => {
  it.each(Object.entries(BUILT))('%s: ops the core takes, that apply, with the captions still in front', (_, build) => {
    const ops = build()
    expect(ops.length).toBeGreaterThan(0)
    expect(refused(ops)).toBeNull()
    const { project } = P.createProject('T')
    const state = { project: { ...project, assets: { a: asset, m: sound }, sequenceIds: ['s'], mainSequence: 's' }, sequences: new Map([['s', { ...seq, tracks: build === BUILT['a clip across to a new sound track'] ? [v1, a1, seq.tracks[3]!] : two.tracks }]]) }
    const done = P.applyOps(state, ops, HUMAN, new Map())
    if (!done.ok) throw new Error(done.error.message)
    const kinds = done.state.sequences.get('s')!.tracks.map((t) => t.kind)
    expect(kinds.lastIndexOf('video')).toBeLessThan(kinds.indexOf('caption'))
  })
  it('the rules here are the core’s own', () => {
    const rust = (p: string) => readFileSync(resolve(__dirname, '../../../crates', p), 'utf8')
    const list = (text: string, at: RegExp) => [...at.exec(text)![1]!.matchAll(/"(\w+)"/g)].map((m) => m[1])
    expect(list(rust('ovs-project/src/ops/types.rs'), /INTERNAL_OPS[^=]*= \[([^\]]*)\]/)).toEqual(INTERNAL_OPS)
    expect(list(rust('ovs-core/src/service.rs'), /let internal = \[([^\]]*)\]/)).toEqual(PLACE_FIELDS)
    expect(list(rust('ovs-core/src/service.rs'), /let only = \[([^\]]*)\]/)).toEqual(['asIs', 'durations'])
    expect(refused([{ op: 'setProject', patch: { width: 1080 }, asIs: true }])).toContain('asIs')
  })
})
