// Under the files a search finds by name: the places where the words are said (said.ts). Play hears one, + puts that
// part after the last clip, a double click or Enter at the playhead, a drag where it is dropped. Files nobody has
// listened to are counted, with the button that has a speech model listen to them.
import { useEffect, useRef, useState } from 'react'
import type { Asset } from '@ovs/project'
import { assetUrl, getMediaToken } from '../api'
import { useT } from '../i18n'
import { clock } from '../media'
import { NeedsModelMark } from '../needs/NeedsModel'
import { openNeedsModel, useHasModel } from '../needs/state'
import { useModels } from '../panels/GeneratePanel'
import { addAsset, ASSET_DRAG_TYPE, PART_DRAG_TYPE } from '../panels/MediaPanel'
import { agentBusy, useStudio } from '../store'
import { useSource } from '../source/shown'
import { carry } from '../timeline/incoming'
import { Video } from '../ui/Video'
import { listenTo, useListeningTo, type Place, type Said } from './said'
import '../styles/said.css'

const keyOf = (p: Place) => `${p.asset} ${p.startSec}`

/** The part of the file, played once: a video shows its picture. */
function Heard({ place, asset, onEnd }: { place: Place; asset: Asset; onEnd(): void }) {
  const [src, setSrc] = useState<string | null>(null)
  const el = useRef<HTMLVideoElement>(null)
  const end = useRef(onEnd)
  end.current = onEnd
  useEffect(() => {
    let live = true
    getMediaToken()
      .then((mt) => live && setSrc(assetUrl(asset.id, asset.kind === 'video' ? 'proxy' : 'original', mt)))
      .catch(() => live && end.current())
    return () => {
      live = false
    }
  }, [asset])
  useEffect(() => {
    const v = el.current
    if (!src || !v) return
    let frame = 0
    const watch = () => {
      if (v.currentTime >= place.outSec) return end.current()
      frame = requestAnimationFrame(watch)
    }
    v.currentTime = place.inSec
    void Promise.resolve(v.play()).then(watch, () => end.current())
    return () => {
      cancelAnimationFrame(frame)
    }
  }, [src])
  return <Video ref={el} src={src ?? undefined} playsInline hidden={asset.kind !== 'video'} onEnded={onEnd} />
}

export function SaidList({ said, assets, fps }: { said: Said; assets: readonly Asset[]; fps: number }) {
  const m = useT()
  const w = m.said
  const held = useStudio(agentBusy)
  const [on, setOn] = useState<string | null>(null)
  // The video plays, or the file in the viewer: this falls silent.
  const fileOn = useSource((s) => s.rate !== 0)
  const playing = useStudio((s) => s.playing) || fileOn
  useEffect(() => {
    if (playing) setOn(null)
  }, [playing])
  const byId = new Map(assets.map((a) => [a.id, a]))
  const places = said.found.flatMap((p) => {
    const asset = byId.get(p.asset)
    return asset ? [{ p, asset }] : []
  })
  // Of one kind only: how many of the others were left out past the first ones is not known.
  const all = places.length === said.found.length ? said.total : places.length
  const partOf = (p: Place) => ({ in: p.inSec, out: p.outSec })
  const add = (p: Place, a: Asset, at?: number) => !held && addAsset(a, { part: partOf(p), ...(at === undefined ? {} : { at }) })
  return (
    <section className="said" aria-label={w.title}>
      {places.length > 0 && (
        <>
          <h3>
            {w.title}
            <span>{all > places.length ? m.media.countOf(places.length, all) : all}</span>
          </h3>
          <ul>
            {places.map(({ p, asset }) => {
              const key = keyOf(p)
              const heard = on === key
              return (
                <li
                  key={key}
                  data-testid="said"
                  data-asset={p.asset}
                  tabIndex={0}
                  draggable
                  title={m.media.howToAdd}
                  onDragStart={(e) => {
                    e.dataTransfer.setData(ASSET_DRAG_TYPE, p.asset)
                    e.dataTransfer.setData(PART_DRAG_TYPE, JSON.stringify(partOf(p)))
                    e.dataTransfer.effectAllowed = 'copy'
                    carry({ kind: 'assets', ids: [p.asset], part: partOf(p) })
                  }}
                  onDoubleClick={(e) => {
                    if (!(e.target as Element).closest('button')) add(p, asset, useStudio.getState().playhead)
                  }}
                  onKeyDown={(e) => {
                    if (e.target !== e.currentTarget) return
                    if (e.key === 'Enter') add(p, asset, useStudio.getState().playhead)
                    else if (e.key === ' ') setOn(heard ? null : key)
                    else return
                    e.preventDefault()
                    e.stopPropagation()
                  }}
                >
                  {heard && <Heard place={p} asset={asset} onEnd={() => setOn((now) => (now === key ? null : now))} />}
                  <button type="button" className="icon" aria-label={heard ? m.soundFiles.stop(p.found) : m.soundFiles.play(p.found)} title={heard ? w.stop : w.play} aria-pressed={heard} onClick={() => setOn(heard ? null : key)}>
                    <svg viewBox="0 0 24 24" aria-hidden="true" className="filled">
                      <path d={heard ? 'M7 7h10v10H7z' : 'M8 5.5v13l11-6.5z'} />
                    </svg>
                  </button>
                  <p>
                    {p.before}
                    <mark>{p.found}</mark>
                    {p.after}
                  </p>
                  <button type="button" className="icon" aria-label={m.media.add} title={m.media.addAtEnd} disabled={held} onClick={() => add(p, asset)}>
                    <svg viewBox="0 0 24 24" aria-hidden="true">
                      <path d="M12 5v14M5 12h14" />
                    </svg>
                  </button>
                  <span className="said-where">
                    <span>{p.name}</span>
                    <span>{clock(p.startSec * fps, fps)}</span>
                  </span>
                </li>
              )
            })}
          </ul>
        </>
      )}
      <Unheard files={said.withoutWords.filter((id) => byId.has(id))} />
    </section>
  )
}

/** The files nobody has listened to, with the button that has it done; `ums`: nobody has listened to them for those. */
export function Unheard({ files, ums = false }: { files: string[]; ums?: boolean }) {
  const { said: w, pauses: p } = useT()
  const { models } = useModels()
  const has = useHasModel('speech-to-text')
  const left = useListeningTo()
  const [asked, setAsked] = useState(false)
  if (left > 0) return <p className="media-note" role="status">{w.listening(left)}</p>
  if (files.length === 0) return null
  const model = models?.find((x) => x.installed && x.kind === 'captions')
  const listen = ums ? p.listen : w.listen
  const need = { tool: listen, job: 'speech-to-text' }
  const go = async () => {
    if (!model) return openNeedsModel(need)
    setAsked(true)
    await listenTo(files, model, ums ? 'ums' : 'file')
    setAsked(false)
  }
  return (
    <p className="media-note">
      <span>{ums ? p.unheard(files.length) : w.unheard(files.length)}</span>
      <NeedsModelMark need={need} />
      <button type="button" disabled={asked || (!model && has !== false)} onClick={() => void go()}>
        {listen}
      </button>
    </p>
  )
}
