// The props of a scene item, changed as one edit; and what the scene's file says of them.
import type { Op, SceneItem, Sequence, Track } from '@ovs/project'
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

/** Sets some of a scene's props; the others stay. `also`: what other chosen scenes get in the same edit. */
export const setSceneProps = (id: string, patch: Record<string, unknown>, also: ReadonlyMap<string, Record<string, unknown>> = new Map(), sequence?: string): boolean =>
  edit((seq) => {
    const ops: Op[] = []
    for (const [scene, props] of [[id, patch] as const, ...also]) {
      const on = sceneIn(seq, scene)
      if (!on || Object.entries(props).every(([k, v]) => on.item.props[k] === v)) continue
      if (on.track.locked) return { ops: [], stopped: { why: 'locked', track: on.track.id } }
      ops.push({ op: 'setItem', sequence: seq.id, item: scene, patch: { props: { ...on.item.props, ...props } }, expect: on.item.version } as Op)
    }
    return ops.length ? { ops } : null
  }, 'textFields', sequence)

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

/** The cards of these scenes, by file: those that are read so far. */
export function useSceneCards(srcs: readonly string[]): ReadonlyMap<string, SceneCard> {
  const project = useStudio((s) => s.project?.id)
  const versions = useStudio((s) => srcs.map((src) => `${src}\n${s.sceneVersions[src] ?? ''}`).join('\n\n'))
  const [cards, setCards] = useState<ReadonlyMap<string, SceneCard>>(new Map())
  useEffect(() => {
    if (!project || !versions) return setCards((was) => (was.size ? new Map() : was))
    let live = true
    const of = versions.split('\n\n').map((x) => x.split('\n') as [string, string])
    void Promise.all(of.map(([src, version]) => sceneHeader(project, src, version).then((card) => [src, card] as const, () => [src, null] as const))).then(
      (got) => live && setCards(new Map(got.flatMap(([src, card]) => (card ? [[src, card] as const] : [])))),
    )
    return () => void (live = false)
  }, [project, versions])
  return cards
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
