// What Python source (the engine, an adapter) asks ffmpeg for by name, against what OVS's own build has (features.json).
// The build leaves most encoders and muxers out, and another ffmpeg on a developer's PC has them all: Follow object, Smooth
// and Upscale read a video's size through `ppm`, which only a user's PC would have shown.
import { features } from './ffmpeg/lib.mjs'

const KINDS = { c: 'codec', codec: 'codec', vcodec: 'codec', acodec: 'codec', scodec: 'codec', f: 'format', vf: 'filter', af: 'filter', filter: 'filter', filter_complex: 'filter', lavfi: 'filter', bsf: 'bsf', pix_fmt: 'pixFmt' }
/** Filters the build leaves out, and ffmpeg's own that need the GPL or a library it is not built with. */
const GONE = [...features.noFilters, ...'ass blackframe boxblur colormatrix cropdetect delogo eq frei0r histeq hqdn3d kerndeint libplacebo mpdecimate nnedi perspective pullup rubberband sab smartblur spp stereo3d subtitles tinterlace vaguedenoiser vidstabdetect vidstabtransform zscale'.split(' ')]
const CHAIN = new RegExp(`^(${[...features.used.filters, ...GONE].join('|')})=`)

/** The strings and brackets of Python source; comments left out, `{...}` of an f-string as one character no name has. */
function tokens(source) {
  const out = []
  for (let i = 0; i < source.length; ) {
    const c = source[i]
    if (c === '#') while (i < source.length && source[i] !== '\n') i++
    else if (/[A-Za-z_]/.test(c) || c === '"' || c === "'") {
      const m = source.slice(i, i + 80).match(/^([A-Za-z_][A-Za-z0-9_]*)?("""|'''|"|')?/)
      const [, word = '', quote] = m
      i += m[0].length
      if (!quote || (word && !/^([rbuf]|[rf][rbf])$/i.test(word))) {
        out.push({ word: word || quote })
        if (quote) i -= quote.length
        continue
      }
      let text = ''
      while (i < source.length && !source.startsWith(quote, i)) {
        if (source[i] === '\\') { text += source.slice(i, i + 2); i += 2 }
        else if (/f/i.test(word) && source[i] === '{' && source[i + 1] !== '{') {
          for (let deep = 0; i < source.length; i++) { deep += source[i] === '{' ? 1 : source[i] === '}' ? -1 : 0; if (!deep) break }
          text += '\0'
          i++
        } else text += source[i++]
      }
      i += quote.length
      out.push({ text })
    } else { if (/\S/.test(c)) out.push({ mark: c }); i++ }
  }
  return out
}

/** The names of the filters of a chain or a graph. */
const filtersOf = (graph) => graph.replace(/\[[^\]]*\]/g, '').split(/(?<!\\)[,;]/).map((f) => f.trim().match(/^([a-z][a-z0-9_]*)(?:@\w+)?(?==|$)/)?.[1]).filter(Boolean)

/** `{encoder, decoder, muxer, demuxer, filter, bsf, pixFmt}`: the names in the source, and `unclear`: options whose name it works out. */
export function namedIn(source) {
  const found = { encoder: new Set(), decoder: new Set(), muxer: new Set(), demuxer: new Set(), filter: new Set(), bsf: new Set(), pixFmt: new Set(), unclear: new Set() }
  if (!/\bffmpeg\b/.test(source)) return found
  const all = tokens(source)
  const open = []
  const within = all.map((t, i) => { if ('([{'.includes(t.mark)) open.push(i); else if (')]}'.includes(t.mark)) open.pop(); return open.at(-1) ?? -1 })
  all.forEach(({ text }, i) => {
    if (text === undefined) return
    const kind = KINDS[text.match(/^-([a-z_]+)(?::[a-z0-9:]+)?$/)?.[1]]
    if (!kind) {
      // A chain put together before the call; other words with a = are options, or what ffprobe is asked.
      if (CHAIN.test(text)) for (const f of filtersOf(text)) if (new RegExp(`(^|[,;])${f}=`).test(text)) found.filter.add(f)
      return
    }
    if (all[i + 1]?.mark !== ',') return
    const value = all[i + 2]?.text
    if (kind === 'filter') return value === undefined ? undefined : filtersOf(value).forEach((f) => found.filter.add(f))
    if (value === undefined || value.includes('\0') && kind !== 'bsf') return found.unclear.add(text)
    // An option counts for the file after it: before an -i it says how that one is read.
    const reads = all.some((t, k) => k > i && t.text === '-i' && within[k] === within[i])
    if (kind === 'codec') { if (value !== 'copy') found[reads ? 'decoder' : 'encoder'].add(value) }
    else if (kind === 'format') { if (value !== 'lavfi') found[reads ? 'demuxer' : 'muxer'].add(value) }
    else if (kind === 'bsf') found.bsf.add(value.split('=')[0])
    else found.pixFmt.add(value)
  })
  return found
}

const spelled = { 'libvpx': 'libvpx_vp8', 'libvpx-vp9': 'libvpx_vp9', f32le: 'pcm_f32le', s16le: 'pcm_s16le' }
const parts = (list) => new Set(list.flatMap((n) => [n, ...n.split(',')]))
/** On every PC: encoders of one maker's card are not among them. */
const HAS = {
  encoder: new Set(features.encoders), muxer: new Set(features.muxers), decoder: parts(features.used.decoders), demuxer: parts(features.used.demuxers),
  filter: new Set(features.used.filters), bsf: new Set(features.used.bsfs), pixFmt: new Set([...features.used.pixFmts, 'bgr0']),
}
const SAID = { bsf: 'bitstream filter', pixFmt: 'pixel format' }

/** What the source names and OVS's ffmpeg does not have or is not checked for, like "encoder ppm". */
export function lacking(source, { tries = [] } = {}) {
  const { unclear, ...named } = namedIn(source)
  return [
    ...Object.entries(named).flatMap(([kind, names]) => [...names].filter((n) => !HAS[kind].has(kind === 'encoder' || kind === 'muxer' ? spelled[n] ?? n : n) && !tries.includes(n)).map((n) => `${SAID[kind] ?? kind} ${n}`)),
    ...[...unclear].map((o) => `${o} whose name is not written beside it`),
  ]
}
