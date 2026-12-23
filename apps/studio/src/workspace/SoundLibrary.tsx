// The library's Sound: the project's sound files, to hear and to put on the timeline.
import { useEffect, useRef, useState } from 'react'
import type { Asset } from '@ovs/project'
import { startAction } from '../actions'
import { assetUrl, getMediaToken } from '../api'
import { useT } from '../i18n'
import { clock, displayName } from '../media'
import { EmptyState } from '../panels/EmptyState'
import { addAsset, ASSET_DRAG_TYPE } from '../panels/MediaPanel'
import { carry } from '../timeline/incoming'
import { useStudio } from '../store'
import { findMedia } from './find'
import { letGo } from '../ui/letGo'
import '../styles/library.css'

export function SoundLibrary() {
  const m = useT()
  const project = useStudio((s) => s.project)
  const [text, setText] = useState('')
  const [heard, setHeard] = useState<string | null>(null)
  const player = useRef<HTMLAudioElement | null>(null)
  const ask = useRef(0)
  const stop = () => {
    ask.current++
    if (player.current) letGo(player.current)
    player.current = null
    setHeard(null)
  }
  // Another section: it falls silent.
  useEffect(() => stop, [])
  // So it does when the video plays.
  const playing = useStudio((s) => s.playing)
  useEffect(() => {
    if (playing) stop()
  }, [playing])
  const listen = async (a: Asset) => {
    stop()
    const mine = ++ask.current
    setHeard(a.id)
    try {
      const mt = await getMediaToken()
      if (mine !== ask.current) return
      const el = new Audio(assetUrl(a.id, 'original', mt))
      el.onended = () => mine === ask.current && stop()
      player.current = el
      await el.play()
    } catch {
      if (mine === ask.current) stop()
    }
  }
  const all = Object.values(project?.assets ?? {}).filter((a) => a.kind === 'audio' && a.role !== 'mask')
  const fps = project?.fps ?? 30
  const importing = (
    <button type="button" onClick={() => void startAction('import')}>
      {m.media.import}
    </button>
  )
  if (all.length === 0) return <EmptyState icon="media" text={m.soundFiles.empty} action={importing} />
  const found = findMedia(all, text, 'all')
  return (
    <div className="lib-list">
      <div className="media-head">
        {importing}
        <span className="media-count">{found.length === all.length ? m.media.count(all.length) : m.media.countOf(found.length, all.length)}</span>
      </div>
      <input type="search" aria-label={m.soundFiles.search} placeholder={m.soundFiles.search} value={text} onChange={(e) => setText(e.target.value)} />
      <ul>
        {found.map((a) => {
          const name = displayName(a)
          const on = heard === a.id
          return (
            <li
              key={a.id}
              data-testid="sound-item"
              data-asset={a.id}
              className="sound-row"
              title={`${a.path}\n${a.missing ? m.media.missing : m.media.howToAdd}`}
              draggable={!a.missing}
              onDragStart={(e) => {
                e.dataTransfer.setData(ASSET_DRAG_TYPE, a.id)
                carry({ kind: 'assets', ids: [a.id] })
                e.dataTransfer.effectAllowed = 'copy'
              }}
              onDoubleClick={(e) => {
                if (!(e.target as Element).closest('button')) addAsset(a, { at: useStudio.getState().playhead })
              }}
            >
              <button type="button" className="icon" aria-label={on ? m.soundFiles.stop(name) : m.soundFiles.play(name)} title={on ? m.soundFiles.stop(name) : m.soundFiles.play(name)} aria-pressed={on} disabled={a.missing === true} onClick={() => (on ? stop() : void listen(a))}>
                <svg viewBox="0 0 24 24" aria-hidden="true" className="filled">
                  <path d={on ? 'M7 7h10v10H7z' : 'M8 5.5v13l11-6.5z'} />
                </svg>
              </button>
              <span className="lib-name">{name}</span>
              <span className="lib-about">{a.missing ? m.media.missing : clock(a.durationFrames, fps)}</span>
              <button type="button" className="icon" aria-label={m.media.add} title={m.media.addAtEnd} disabled={a.missing === true} onClick={() => addAsset(a)}>
                <svg viewBox="0 0 24 24" aria-hidden="true">
                  <path d="M12 5v14M5 12h14" />
                </svg>
              </button>
            </li>
          )
        })}
      </ul>
      {found.length === 0 && <p className="lib-note">{m.media.noneFound}</p>}
    </div>
  )
}
