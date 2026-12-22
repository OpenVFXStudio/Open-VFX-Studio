// The props of a scene item, changed as one edit; and what the scene's file says of them.
import type { SceneItem, Sequence, Track } from '@ovs/project'
import { useEffect, useState } from 'react'
import { getMediaToken, mediaUrl } from '../api'
import { useStudio } from '../store'
import { edit } from './edit'
import { headerOf, type SceneCard } from './fields'

export function sceneIn(seq: Sequence | undefined, id: string | undefined): { track: Track; item: SceneItem } | null {
  if (!id) return null
  for (const track of seq?.tracks ?? []) for (const item of track.items) if (item.id === id) return item.type === 'scene' ? { track, item } : null
  return null
}

/** Sets some of a scene's props; the others stay. */
export const setSceneProps = (id: string, patch: Record<string, unknown>): boolean =>
  edit((seq) => {
    const on = sceneIn(seq, id)
    if (!on || Object.entries(patch).every(([k, v]) => on.item.props[k] === v)) return null
    if (on.track.locked) return { ops: [], stopped: { why: 'locked', track: on.track.id } }
    return { ops: [{ op: 'setItem', sequence: seq.id, item: id, patch: { props: { ...on.item.props, ...patch } }, expect: on.item.version }] }
  }, 'textFields')

const read = new Map<string, Promise<SceneCard | null>>()
export const forgetHeaders = (): void => read.clear()

/** The header of a scene of the project, read once for each version of its file. */
function sceneHeader(project: string, src: string, version: string): Promise<SceneCard | null> {
  const key = [project, src, version].join('\n')
  let got = read.get(key)
  if (!got) {
    // A folder scene is its index.html; a React scene has its line in the file.
    const file = /\.[a-z]+$/i.test(src) ? src : `${src}/index.html`
    got = getMediaToken()
      .then((mt) => fetch(mediaUrl(file, mt)))
      .then(async (r) => (r.ok ? headerOf(await r.text()) : null))
    got.catch(() => read.delete(key))
    read.set(key, got)
  }
  return got
}

/** The card of the scene chosen; null while it is read, and for a scene without one. */
export function useSceneCard(src: string | undefined): SceneCard | null {
  const project = useStudio((s) => s.project?.id)
  const version = useStudio((s) => (src ? (s.sceneVersions[src] ?? '') : ''))
  const key = `${project} ${src} ${version}`
  const [card, setCard] = useState<{ key: string; of: SceneCard | null } | null>(null)
  useEffect(() => {
    if (!project || !src) return
    let live = true
    void sceneHeader(project, src, version)
      .catch(() => null)
      .then((of) => live && setCard({ key, of }))
    return () => void (live = false)
  }, [project, src, version, key])
  // A new version keeps the fields of the last one until it is read: they do not blink while an agent works on it.
  return card && (card.key === key || card.key.startsWith(`${project} ${src} `)) ? card.of : null
}
