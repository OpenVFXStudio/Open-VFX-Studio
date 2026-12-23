// The rows of the inspector's Video, Effects, Colour, Sound and Speed tabs (stage 1 of Open-VFX-Studio-dev specs/2026-12-17-effects-keyframes-speed-design.md): the selected
// clip's or scene's transform, a clip's speed (SpeedSection, stage 2), colour, effects (EffectsList) and sound, each
// keyframable value a KeyedRow at the playhead. Every
// change is one setItem through the same ops the agent's tools use; a Subject-on-top copy follows its original there.
import { useEffect, useRef, useState, type ReactNode } from 'react'
import { BLEND_MODES, DEFAULT_TRANSFORM, itemEnd, type AdjustmentItem, type Blend, type ClipItem, type Color, type Keyed, type SceneItem } from '@ovs/project'
import { itemKeyFrame, itemTimelineFrame } from '@ovs/project/resolve'
import { valueAt } from '@ovs/project/keys'
import { NEUTRAL } from '@ovs/project/values'
import { useT } from '../i18n'
import type { Lie } from '../preview/hands'
import { useHand } from '../preview/inHand'
import { agentBusy, useStudio } from '../store'
import { EffectsList } from './EffectsList'
import { EmptyState } from './EmptyState'
import { KeyedRow } from './KeyedRow'
import { SHOW_PROPERTIES, takeWantedSection } from './showProperties'
import { SpeedRows } from './SpeedSection'
import { readKept, writeKept } from '../kept'
import type { BaseTab } from '../workspace/registry'
import { differs, othersOf, togetherOps, useChosen, type Change, type Chosen } from '../workspace/together'
import { NoiseSection } from '../sound/NoiseSection'
import { BeatSection, DuckSection, PanSection, ToneSection, VoiceSection } from '../sound/SoundSections'

type Item = ClipItem | SceneItem | AdjustmentItem
type TransformKey = 'x' | 'y' | 'scale' | 'scaleX' | 'scaleY' | 'rotation' | 'opacity' | 'anchorX' | 'anchorY' | 'cropLeft' | 'cropRight' | 'cropTop' | 'cropBottom'
type ColorKey = keyof Color & ('exposure' | 'contrast' | 'saturation' | 'temperature' | 'vibrance')

/** How a row is shown: the slider's ends and step in shown units, `factor` = shown / stored, `lo`..`hi` what may be
 *  typed (default: the slider's ends), and the unit. */
type Spec = { min: number; max: number; step: number; factor?: number; lo?: number; hi?: number; unit?: 'px' | 'percent' | 'degrees' | 'db' }

const PCT: Spec = { min: 0, max: 100, step: 1, factor: 100, unit: 'percent' }
const SIZE: Spec = { min: 0, max: 400, step: 1, factor: 100, hi: Infinity, unit: 'percent' }
const CROP: Spec = { min: 0, max: 100, step: 1, factor: 100, unit: 'percent' }
const GRADE: Spec = { min: -1, max: 1, step: 0.01 }

/** Where a heading's fold is kept: only the user's own choices, by section. */
const FOLDS_KEY = 'ovs.properties.folded'
/** Sections that start folded: used now and then, they would push Effects and Colour a long scroll down. */
const FOLDED_FIRST: Record<string, boolean> = { crop: true, flip: true, blend: true }
type Folds = Record<string, boolean>

function readFolds(): Folds {
  try {
    const v: unknown = JSON.parse(readKept(FOLDS_KEY) || '{}')
    if (!v || typeof v !== 'object' || Array.isArray(v)) return {}
    return Object.fromEntries(Object.entries(v).filter((e): e is [string, boolean] => typeof e[1] === 'boolean'))
  } catch {
    return {}
  }
}

/** The folds of the inspector's sections: a section folded once stays folded for every clip, across restarts. */
export function useFolds() {
  const [folds, setFolds] = useState<Folds>(readFolds)
  const put = (id: string, folded: boolean) => {
    setFolds((f) => ({ ...f, [id]: folded }))
    // Onto what is kept now: other parts of the inspector keep theirs in the same place.
    writeKept(FOLDS_KEY, JSON.stringify({ ...readFolds(), [id]: folded }))
  }
  return {
    /** Unfolds it, for this once. */
    show: (id: string) => setFolds((f) => ({ ...f, [id]: false })),
    of: (id: string, first?: boolean) => {
      const folded = folds[id] ?? first ?? FOLDED_FIRST[id] ?? false
      return { id, folded, onFold: () => put(id, !folded) }
    },
  }
}

/** `tab`: only the sections of that tab of the inspector (left out: all of them, one under another). */
export function PropertiesPanel({ tab }: { tab?: BaseTab } = {}) {
  const m = useT()
  const { of: fold, show: unfold } = useFolds()
  const on = (t: BaseTab) => tab === undefined || tab === t
  // A section asked for from elsewhere (a clip's menu, Speed…) is unfolded and brought into sight.
  const box = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const show = () => {
      const id = takeWantedSection()
      if (id === null) return
      unfold(id)
      requestAnimationFrame(() => {
        const el = box.current?.querySelector<HTMLElement>(`[data-section="${id}"]`)
        el?.scrollIntoView?.({ block: 'start' })
        el?.querySelector<HTMLElement>('.props-fold')?.focus({ preventScroll: true })
      })
    }
    show()
    window.addEventListener(SHOW_PROPERTIES, show)
    return () => window.removeEventListener(SHOW_PROPERTIES, show)
  }, [])
  const project = useStudio((s) => s.project)
  const seq = useStudio((s) => (s.currentSequence ? s.sequences.get(s.currentSequence) : undefined))
  const selected = useStudio((s) => s.selection[0] ?? null)
  // Dragged on the picture, its numbers go along.
  const hand = useHand((s) => s.drag?.items.find((x) => x.item === selected)?.to)
  const playhead = useStudio((s) => s.playhead)
  const busy = useStudio(agentBusy)
  const chosen = useChosen()
  const its = seq?.tracks.find((t) => t.items.some((i) => i.id === selected))
  const found = its?.items.find((i) => i.id === selected)
  // Edits wait: an agent works, or the track is locked.
  const held = busy || !!its?.locked
  if (!project || !seq || !found || (found.type !== 'clip' && found.type !== 'scene' && found.type !== 'adjustment')) return <EmptyState icon="sliders" text={m.properties.empty} />
  const item: Item = found
  const asset = item.type === 'clip' ? project.assets[item.asset] : undefined
  // On a sound track a video is only heard.
  const picture = item.type === 'scene' || (asset !== undefined && asset.kind !== 'audio' && its?.kind !== 'audio')
  const sound = item.type === 'clip' && asset !== undefined && asset.kind !== 'image' && asset.hasAudio
  // An adjustment clip has no picture of its own to place: effects and colour, for what is beneath it.
  const adjusts = item.type === 'adjustment'
  const looks = item.type === 'adjustment' || (picture && item.type === 'clip')
  if (!picture && !sound && !adjusts) return <EmptyState icon="sliders" text={m.properties.empty} />
  // Speed is for footage and sound; a still looks the same at any speed.
  const speed = item.type === 'clip' && (asset?.kind === 'video' || asset?.kind === 'audio')

  // Key times: at the playhead, and the ones the item shows on the timeline.
  const keyFrame = itemKeyFrame(item, playhead - item.start)
  // The key times of both ends, lowest first: a reversed clip's run backwards.
  const ends = [itemKeyFrame(item, 0), itemKeyFrame(item, itemEnd(item) - item.start - 1)]
  const range = { from: Math.min(...ends), to: Math.max(...ends) }
  // On the item is decided in timeline frames: frames just off a slowed clip round to its end key times.
  const onItem = playhead >= item.start && playhead < itemEnd(item)
  // The others chosen that have the field change with it.
  const others = (takes: (c: Chosen) => boolean) => othersOf(useStudio.getState(), item.id, takes)
  const [placed, coloured, heard] = [others((c) => c.picture), others((c) => c.looks), others((c) => c.sound)]
  const send = (patch: Record<string, unknown>, change: Change = { f: keyFrame, how: 'set' }) =>
    void useStudio.getState().applyLocal(togetherOps(seq.id, item, patch, change, patch.transform ? placed : patch.color ? coloured : heard))
  // A key time the clip never shows (speed) has no frame to jump to.
  const jump = (f: number) => {
    const t = itemTimelineFrame(item, f)
    if (t !== null) useStudio.getState().setPlayhead(t)
  }
  // The rows' handlers act on this item at this version: the token tells a row when they change, so plain rows sit out
  // playback frames (KeyedRow is memoized) and read the playhead when their diamond is clicked.
  const edits = `${seq.id} ${chosen.map((c) => `${c.item.id} ${c.item.version}`).join(' ')}`
  const keyFrameNow = () => itemKeyFrame(item, useStudio.getState().playhead - item.start)
  const W = project.width
  const H = project.height

  const row = (id: string, label: string, keyed: Keyed, spec: Spec, mixed: boolean, onChange: (next: Keyed, change: Change) => void, live?: number) => (
    <KeyedRow
      key={id}
      id={id}
      label={label}
      keyed={keyed}
      {...(live !== undefined ? { live } : {})}
      keyFrame={keyFrame}
      range={range}
      onItem={onItem}
      min={spec.min}
      max={spec.max}
      step={spec.step}
      held={held}
      mixed={mixed}
      onChange={onChange}
      onJump={jump}
      timelineOf={(f) => itemTimelineFrame(item, f)}
      playhead={playhead}
      edits={edits}
      keyFrameNow={keyFrameNow}
      {...(spec.factor !== undefined ? { factor: spec.factor } : {})}
      {...(spec.lo !== undefined ? { lo: spec.lo } : {})}
      {...(spec.hi !== undefined ? { hi: spec.hi } : {})}
      {...(spec.unit ? { unit: m.properties.unit[spec.unit] } : {})}
    />
  )
  const t = item.type === 'adjustment' ? DEFAULT_TRANSFORM : item.transform
  const apart = (among: Chosen[], block: 'transform' | 'color' | '', k: string, keyed: Keyed) => among.length > 0 && differs(valueAt(keyed, keyFrame), among, block, k, playhead)
  const tRow = (k: TransformKey, spec: Spec) => row(k, m.properties[k], t[k] ?? NEUTRAL[k], spec, apart(placed, 'transform', k, t[k] ?? NEUTRAL[k]), (next, change) => send({ transform: { [k]: next } }, change), hand?.[k as keyof Lie])
  const color = item.type === 'scene' ? undefined : item.color
  const cRow = (k: ColorKey, spec: Spec) => row(k, m.properties[k], color?.[k] ?? NEUTRAL[k], spec, apart(coloured, 'color', k, color?.[k] ?? NEUTRAL[k]), (next, change) => send({ color: { [k]: next } }, change))
  const px = (n: number): Spec => ({ min: -n, max: n, step: 1, lo: -Infinity, hi: Infinity, unit: 'px' })
  const blend: Blend = t.blend ?? 'normal'
  const flip = (k: 'flipX' | 'flipY') => (
    <button type="button" aria-pressed={t[k] === true} className={t[k] ? 'prop-toggle on' : 'prop-toggle'} disabled={held} onClick={() => send({ transform: { [k]: !t[k] } })}>
      {m.properties[k]}
    </button>
  )

  return (
    <div ref={box} className="props-panel" key={item.id}>
      {picture && on('video') && (
        <Section title={m.properties.position} {...fold('position')}>
          {tRow('x', px(W))}
          {tRow('y', px(H))}
          {tRow('scale', SIZE)}
          {tRow('scaleX', SIZE)}
          {tRow('scaleY', SIZE)}
          {tRow('rotation', { min: -180, max: 180, step: 1, lo: -Infinity, hi: Infinity, unit: 'degrees' })}
          {tRow('opacity', PCT)}
          {tRow('anchorX', px(W))}
          {tRow('anchorY', px(H))}
        </Section>
      )}
      {looks && on('effects') && (
        // Right under Position and size, so Add effect is near the top; its heading comes with the list (Add effect at
        // its right).
        <section data-section="effects" aria-label={m.effects.title}>
          <EffectsList sequence={seq.id} item={item} fps={project.fps} keyFrame={keyFrame} range={range} onClip={onItem} held={held} onJump={jump} playhead={playhead} keyFrameNow={keyFrameNow} />
        </section>
      )}
      {speed && item.type === 'clip' && on('speed') && (
        <Section title={m.properties.speedSection} bare={tab !== undefined} {...fold('speed')}>
          <SpeedRows sequence={seq.id} item={item} playhead={playhead} onItem={onItem} held={held} />
        </Section>
      )}
      {looks && on('colour') && (
        <Section title={tab ? m.properties.basic : m.properties.colour} {...fold('colour')}>
          {cRow('exposure', { min: -3, max: 3, step: 0.05 })}
          {cRow('contrast', GRADE)}
          {cRow('saturation', GRADE)}
          {cRow('temperature', GRADE)}
          {cRow('vibrance', GRADE)}
        </Section>
      )}
      {picture && on('video') && (
        <>
          <Section title={m.properties.crop} {...fold('crop')}>
            {tRow('cropLeft', CROP)}
            {tRow('cropRight', CROP)}
            {tRow('cropTop', CROP)}
            {tRow('cropBottom', CROP)}
          </Section>
          <Section title={m.properties.flip} {...fold('flip')}>
            <div className="prop-toggles">
              {flip('flipX')}
              {flip('flipY')}
            </div>
          </Section>
          <Section title={m.properties.blend} {...fold('blend')}>
            <div role="radiogroup" aria-label={m.properties.blend} className="gen-pills">
              {BLEND_MODES.map((k) => (
                <label key={k} className={blend === k ? 'gen-pill on' : 'gen-pill'}>
                  <input type="radio" name={`blend-${item.id}`} checked={blend === k} disabled={held} onChange={() => send({ transform: { blend: k } })} />
                  {m.properties.blendMode[k]}
                </label>
              ))}
            </div>
          </Section>
        </>
      )}
      {sound && item.type === 'clip' && on('sound') && (
        <Section title={m.properties.sound} bare={tab !== undefined} {...fold('sound')}>
          {row('volumeDb', m.properties.volume, item.volumeDb, { min: -60, max: 12, step: 0.5, unit: 'db' }, apart(heard, '', 'volumeDb', item.volumeDb), (next, change) => send({ volumeDb: next }, change))}
          <PanSection />
        </Section>
      )}
      {sound && item.type === 'clip' && on('sound') && (
        <>
          <Section title={m.noise.title} {...fold('soundNoise')}>
            <NoiseSection />
          </Section>
          <Section title={m.sound.tone} {...fold('soundTone')}>
            <ToneSection />
          </Section>
          <Section title={m.sound.voice} {...fold('soundVoice')}>
            <VoiceSection />
          </Section>
          <Section title={m.sound.duck} {...fold('soundDuck')}>
            <DuckSection />
          </Section>
          <Section title={m.sound.beats} {...fold('soundBeats')}>
            <BeatSection />
          </Section>
        </>
      )}
    </div>
  )
}

/** A section whose heading folds it: folded, only the heading shows (its rows are not made at all). Folding changes
 *  only what shows, so it stays open to the user while an agent works. */
/** `bare`: without its heading, always open: the one the tab is named after. */
export function Section({ id, title, bare = false, folded, onFold, children }: { id: string; title: string; bare?: boolean; folded: boolean; onFold: () => void; children: ReactNode }) {
  if (bare)
    return (
      <section data-section={id} aria-label={title}>
        {children}
      </section>
    )
  return (
    <section data-section={id} aria-label={title} className={folded ? 'props-folded' : undefined}>
      <h3>
        <button type="button" className="props-fold" aria-expanded={!folded} onClick={onFold}>
          <svg className="props-chevron" viewBox="0 0 12 12" aria-hidden="true">
            <path d="M3 4.5l3 3 3-3" />
          </svg>
          {title}
        </button>
      </h3>
      {!folded && children}
    </section>
  )
}
