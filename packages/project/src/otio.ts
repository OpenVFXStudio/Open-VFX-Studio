// OpenTimelineIO export (pure, browser-safe: no node imports). Schema names follow OTIO's JSON serialization;
// markers use Marker.2 (current OTIO). Times are RationalTime at the project fps.
import { isKeyed, plainValue } from './keys.js'
import { itemEnd, type ClipItem, type Item, type Project, type Sequence, type Track } from './schema.js'
import { clipLength } from './timemap.js'

export type OtioOptions = {
  /** Rendered .mov per scene: keyed by scene item id (preferred) or by scene src. Absolute paths or URLs. */
  sceneFiles: Record<string, string>
  /** Resolves relative asset paths; absolute paths and URLs are used as given. */
  projectDir?: string
}

type Json = Record<string, unknown>

const isUrl = (p: string) => /^[A-Za-z][A-Za-z0-9+.-]+:\/\//.test(p)
const BS = String.fromCharCode(92)
const slashes = (p: string) => p.split(BS).join('/')
const isAbs = (p: string) => /^[A-Za-z]:[/]/.test(slashes(p)) || p.startsWith('/') || p.startsWith(BS)

/** Pure file URL for an absolute path (Windows drive paths and POSIX). */
export function fileUrl(p: string): string {
  if (isUrl(p)) return p
  let s = slashes(p)
  if (/^[A-Za-z]:\//.test(s)) s = '/' + s
  else if (s.startsWith('//')) return 'file:' + encodeURI(s).replace(/[?#]/g, encodeURIComponent)
  return 'file://' + encodeURI(s).replace(/[?#]/g, encodeURIComponent)
}

const rt = (value: number, rate: number): Json => ({ OTIO_SCHEMA: 'RationalTime.1', rate, value })
const tr = (start: number, dur: number, rate: number): Json => ({ OTIO_SCHEMA: 'TimeRange.1', start_time: rt(start, rate), duration: rt(dur, rate) })

function marker(name: string, at: number, dur: number, rate: number, color: string, kind: string): Json {
  return { OTIO_SCHEMA: 'Marker.2', name, color, comment: '', marked_range: tr(at, dur, rate), metadata: { ovs: { kind } } }
}

function reference(target: string, available: Json | null): Json {
  return { OTIO_SCHEMA: 'ExternalReference.1', name: '', target_url: fileUrl(target), available_range: available, metadata: {} }
}

/** A clip's speed in OTIO: a constant speed is a LinearTimeWarp; a ramp has no OTIO form, so its fields stay in
 *  `metadata.ovs`. See "Calls made in this plan" in Open-VFX-Studio-dev (plans/2026-12-17-clip-speed). */
function speedOf(c: ClipItem): { effects: Json[]; ovs: Json } {
  if (c.speed === undefined) return { effects: [], ovs: {} }
  if (!isKeyed(c.speed)) return { effects: [{ OTIO_SCHEMA: 'LinearTimeWarp.1', name: '', effect_name: 'LinearTimeWarp', time_scalar: c.speed, metadata: {} }], ovs: {} }
  return { effects: [], ovs: { speed: c.speed, speedFrom: c.speedFrom, ...(c.speedCut !== undefined ? { speedCut: c.speedCut } : {}) } }
}

function sequenceMarkers(seq: Sequence, rate: number): Json[] {
  const out: Json[] = seq.markers.map((m) => {
    const v = marker(m.label, m.at, 0, rate, m.kind === 'chapter' ? 'GREEN' : 'RED', m.kind)
    // OTIO's marker colours are names, so the exact one rides in the metadata.
    return m.color === undefined ? v : { ...v, metadata: { ovs: { kind: m.kind, color: m.color } } }
  })
  for (const t of seq.tracks) {
    if (t.muted) continue
    for (const it of t.items) if (it.type === 'caption') out.push(marker(it.text, it.start, it.duration, rate, 'CYAN', 'caption'))
  }
  return out.sort((a, b) => ((a.marked_range as Json).start_time as Json).value as number - (((b.marked_range as Json).start_time as Json).value as number))
}

function stackOf(project: Project, sequences: Map<string, Sequence>, seq: Sequence, opts: OtioOptions, name: string, range: Json | null, trail: string[]): Json {
  const rate = project.fps
  const children = seq.tracks.filter((t) => t.kind !== 'caption').map((t) => trackOf(project, sequences, t, opts, trail))
  return { OTIO_SCHEMA: 'Stack.1', name, source_range: range, effects: [], markers: sequenceMarkers(seq, rate), enabled: true, children, metadata: { ovs: { sequence: seq.id } } }
}

function itemOf(project: Project, sequences: Map<string, Sequence>, item: Item, opts: OtioOptions, trail: string[]): Json | null {
  const rate = project.fps
  const base = { effects: [], markers: [], enabled: true }
  switch (item.type) {
    case 'caption':
      return null // becomes a marker
    case 'adjustment':
    case 'blur':
      return null // OTIO has no such effect
    case 'clip': {
      const asset = project.assets[item.asset]
      if (!asset) throw new Error(`clip ${item.id} references unknown asset ${item.asset}`)
      const p = isAbs(asset.path) || isUrl(asset.path) || !opts.projectDir ? asset.path : slashes(opts.projectDir).replace(/[/]+$/, '') + '/' + slashes(asset.path)
      if (asset.durationFrames > 0 && item.out > asset.durationFrames) throw new Error(`clip ${item.id} out (${item.out}) exceeds asset ${item.asset} length (${asset.durationFrames})`)
      const avail = asset.durationFrames > 0 ? tr(0, asset.durationFrames, rate) : null
      const speed = speedOf(item)
      return { OTIO_SCHEMA: 'Clip.1', name: slashes(asset.path).split('/').pop() ?? item.id, source_range: tr(item.in, clipLength(item), rate), media_reference: reference(p, avail), ...base, effects: speed.effects, metadata: { ovs: { item: item.id, volumeDb: plainValue(item.volumeDb), ...speed.ovs, ...(item.link === undefined ? {} : { link: item.link }) } } }
    }
    case 'scene': {
      const file = opts.sceneFiles[item.id] ?? opts.sceneFiles[item.src]
      if (!file) throw new Error(`scene ${item.id} (${item.src}) has no rendered file`)
      return { OTIO_SCHEMA: 'Clip.1', name: slashes(item.src).split('/').pop() ?? item.id, source_range: tr(0, item.duration, rate), media_reference: reference(file, tr(0, item.duration, rate)), ...base, metadata: { ovs: { item: item.id, scene: item.src } } }
    }
    case 'sequence': {
      const inner = sequences.get(item.sequence)
      if (!inner) throw new Error(`sequence item ${item.id} references unknown sequence ${item.sequence}`)
      if (trail.includes(inner.id)) throw new Error(`sequence ${inner.id} contains itself`)
      return { ...stackOf(project, sequences, inner, opts, inner.name, tr(item.in, item.out - item.in, rate), [...trail, inner.id]), metadata: { ovs: { item: item.id, sequence: inner.id } } }
    }
  }
}

function trackOf(project: Project, sequences: Map<string, Sequence>, track: Track, opts: OtioOptions, trail: string[]): Json {
  const rate = project.fps
  const children: Json[] = []
  let cursor = 0
  for (const it of [...track.items].sort((a, b) => a.start - b.start)) {
    const c = itemOf(project, sequences, it, opts, trail)
    if (!c) continue
    if (it.start < cursor) throw new Error(`items overlap on track ${track.name}: ${it.id} starts at ${it.start} before ${cursor}`)
    if (it.start > cursor) children.push({ OTIO_SCHEMA: 'Gap.1', name: '', source_range: tr(0, it.start - cursor, rate), effects: [], markers: [], enabled: true, metadata: {} })
    children.push(c)
    cursor = itemEnd(it)
  }
  // The fields OTIO has no place for (absent when not set).
  const { locked, solo, ripple, height, color, group } = track
  const fields = Object.fromEntries(Object.entries({ locked, solo, ripple, height, color, group }).filter(([, v]) => v !== undefined))
  return { OTIO_SCHEMA: 'Track.1', name: track.name, source_range: null, effects: [], markers: [], enabled: !track.muted, kind: track.kind === 'audio' ? 'Audio' : 'Video', children, metadata: { ovs: { track: track.id, ...fields } } }
}

/** Builds the OTIO JSON object for one sequence. Throws if a scene has no rendered file in `opts.sceneFiles`. */
export function toOtio(project: Project, sequences: Map<string, Sequence>, sequenceId: string, opts: OtioOptions): Json {
  const seq = sequences.get(sequenceId)
  if (!seq) throw new Error(`sequence ${sequenceId} not found`)
  const stack = stackOf(project, sequences, seq, opts, 'tracks', null, [seq.id])
  return { OTIO_SCHEMA: 'Timeline.1', name: `${project.name} - ${seq.name}`, global_start_time: rt(0, project.fps), tracks: stack, metadata: { ovs: { project: project.id, fps: project.fps, width: project.width, height: project.height } } }
}
