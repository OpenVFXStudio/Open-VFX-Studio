// A double click on words in the picture opens them where they are: a caption's text, or a field of a text template. The
// scene's page says where its texts are (`data-text`, answered by the core's scene bridge); a caption is where it is drawn.
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { useT } from '../i18n'
import { layersAt } from '../preview/player'
import { usePreviewPrefs } from '../preview/prefs'
import { agentBusy, useStudio } from '../store'
import { setDraft } from './draft'
import { edit, lineNow, sequenceNow } from './edit'
import { setText } from './lines'
import { sceneIn, setSceneProps, useSceneCard } from './sceneText'
import { placeOf, useWordsKept } from './waiting'

interface Box { x: number; y: number; w: number; h: number }
type Target = { item: string; box: Box; place: string } & ({ kind: 'caption' } | { kind: 'scene'; name: string })

/** The box around `r` (in the page of `el`) on the stage, through every transform between the two. */
export function onStage(el: HTMLElement, stage: HTMLElement, r: Box): { box: Box; has(x: number, y: number): boolean } {
  let m = new DOMMatrix()
  for (let n: HTMLElement | null = el; n && n !== stage; n = n.offsetParent as HTMLElement | null) {
    const cs = getComputedStyle(n)
    const [ox = 0, oy = 0] = cs.transformOrigin.split(' ').map(parseFloat)
    const own = cs.transform === 'none' ? new DOMMatrix() : new DOMMatrix(cs.transform)
    m = new DOMMatrix().translate(n.offsetLeft + ox, n.offsetTop + oy).multiply(own).translate(-ox, -oy).multiply(m)
  }
  const at = [[r.x, r.y], [r.x + r.w, r.y], [r.x, r.y + r.h], [r.x + r.w, r.y + r.h]].map(([x, y]) => m.transformPoint(new DOMPoint(x, y)))
  const xs = at.map((p) => p.x)
  const ys = at.map((p) => p.y)
  const [x, y] = [Math.min(...xs), Math.min(...ys)]
  return {
    box: { x, y, w: Math.max(...xs) - x, h: Math.max(...ys) - y },
    has: (px, py) => {
      const p = m.inverse().transformPoint(new DOMPoint(px, py))
      return p.x >= r.x && p.x <= r.x + r.w && p.y >= r.y && p.y <= r.y + r.h
    },
  }
}

/** Where a scene's page has its texts now; none when it does not answer (a page without the bridge). */
function textsOf(frame: HTMLIFrameElement, id: string): Promise<({ name: string } & Box)[]> {
  return new Promise((resolve) => {
    const done = (v: ({ name: string } & Box)[]) => {
      clearTimeout(late)
      window.removeEventListener('message', hear)
      resolve(v)
    }
    const hear = (e: MessageEvent) => {
      const d = e.data as { type?: string; id?: string; texts?: ({ name: string } & Box)[] } | null
      if (e.source === frame.contentWindow && d?.type === 'ovs:texts' && d.id === id) done(d.texts ?? [])
    }
    const late = setTimeout(() => done([]), 250)
    window.addEventListener('message', hear)
    frame.contentWindow?.postMessage({ type: 'ovs:texts', id }, '*')
  })
}

/** Where a caption's words are on the screen now. */
export function captionRect(stage: HTMLElement, id: string): DOMRect | undefined {
  const el = stage.querySelector(`[data-caption="${id}"]`)
  // A caption with a look is drawn in a frame of the picture's size: its words are the box inside.
  return (el?.matches('.caption-frame') ? el.firstElementChild?.firstElementChild : el)?.getBoundingClientRect()
}

/** The words under a point of the stage, the front ones first. */
async function wordsAt(stage: HTMLElement, x: number, y: number): Promise<Target | null> {
  const s = useStudio.getState()
  const place = placeOf(s)
  const front = layersAt(s.playhead, s).filter((l) => l.type === 'caption' || l.type === 'scene').sort((a, b) => b.z - a.z)
  const o = stage.getBoundingClientRect()
  for (const l of front) {
    if (l.type === 'caption') {
      const r = captionRect(stage, l.itemId)
      if (r && x >= r.left - o.left && x <= r.right - o.left && y >= r.top - o.top && y <= r.bottom - o.top)
        return { kind: 'caption', item: l.itemId, place, box: { x: r.left - o.left, y: r.top - o.top, w: r.width, h: r.height } }
      continue
    }
    const frame = stage.querySelector<HTMLIFrameElement>(`[data-testid="scene-${l.itemId}"] iframe`)
    if (!frame) continue
    const hits = (await textsOf(frame, l.itemId)).map((t) => ({ t, ...onStage(frame, stage, t) })).filter((h) => h.has(x, y))
    const hit = hits.at(-1)
    if (hit) return { kind: 'scene', item: l.itemId, place, name: hit.t.name, box: hit.box }
  }
  return null
}

/** Mounted in the preview's stage. `onOpen`: the picture stops, so the words stay under the box. */
export function TextOnPicture({ onOpen }: { onOpen(): void }) {
  const mark = useRef<HTMLSpanElement>(null)
  const [on, setOn] = useState<Target | null>(null)
  const place = useStudio(placeOf)
  // Its place is another one now: it does not come back with it.
  useEffect(() => setOn(null), [place])
  const open = useRef(onOpen)
  open.current = onOpen
  useEffect(() => {
    const stage = mark.current?.parentElement
    if (!stage) return
    const dbl = (e: MouseEvent) => {
      const s = useStudio.getState()
      // The other tools draw on the picture, and an open editor over it has its own double clicks.
      if (usePreviewPrefs.getState().tool !== 'select' || s.controlEdit || s.vfxPick || (e.target as HTMLElement).closest('.words-on-picture')) return
      const o = stage.getBoundingClientRect()
      void wordsAt(stage, e.clientX - o.left, e.clientY - o.top).then((t) => {
        if (!t || t.place !== placeOf(useStudio.getState())) return
        open.current()
        s.setSelection([t.item])
        const seq = sequenceNow()
        const locked = seq?.tracks.find((tr) => tr.items.some((i) => i.id === t.item))?.locked
        if (!locked && !agentBusy(useStudio.getState())) setOn(t)
      })
    }
    stage.addEventListener('dblclick', dbl)
    return () => stage.removeEventListener('dblclick', dbl)
  }, [])
  return (
    <>
      <span ref={mark} hidden />
      {on?.place === place && <Editor key={`${place} ${on.item} ${on.kind === 'scene' ? on.name : ''}`} on={on} stage={mark} onClose={() => setOn(null)} />}
    </>
  )
}

function Editor({ on, stage, onClose }: { on: Target; stage: React.RefObject<HTMLSpanElement | null>; onClose(): void }) {
  const m = useT().words
  const seq = useStudio((s) => (s.currentSequence ? s.sequences.get(s.currentSequence) : undefined))
  const scene = on.kind === 'scene' ? sceneIn(seq, on.item)?.item : undefined
  const card = useSceneCard(scene?.src)
  const line = on.kind === 'caption' && seq ? lineNow(seq, on.item) : undefined
  const name = on.kind === 'scene' ? on.name : ''
  const now = line ? line.text : String(scene?.props[name] ?? card?.props[name] ?? '')
  const field = card?.fields?.find((f) => f.name === name)
  const many = !!line || (field?.kind === 'text' && (field.lines ?? 1) > 1)
  const [text, setTyped] = useState<string | null>(null)
  const box = useRef<HTMLDivElement>(null)
  const area = useRef<HTMLTextAreaElement>(null)
  const over = useRef(false)
  useWordsKept({ item: on.item, ...(on.kind === 'scene' ? { prop: on.name } : {}) }, () => (over.current || text === now ? null : text))

  // Under the words, or above them where there is no room; always inside the picture.
  useLayoutEffect(() => {
    const el = box.current
    const st = stage.current?.parentElement
    if (!el || !st) return
    const gap = 8
    const below = on.box.y + on.box.h + gap
    const top = below + el.offsetHeight + gap <= st.clientHeight ? below : on.box.y - el.offsetHeight - gap
    el.style.top = `${Math.max(gap, Math.min(top, st.clientHeight - el.offsetHeight - gap))}px`
    el.style.left = `${Math.max(gap, Math.min(on.box.x + (on.box.w - el.offsetWidth) / 2, st.clientWidth - el.offsetWidth - gap))}px`
  }, [on, stage])
  useEffect(() => {
    area.current?.focus()
    area.current?.select()
    return () => setDraft(null)
  }, [])
  const finish = (keep: boolean) => {
    if (over.current) return
    const changed = keep && text !== null && text !== now
    // An agent works: what was typed waits here.
    if (changed && useStudio.getState().refusedNow()) return
    over.current = true
    setDraft(null)
    if (changed) {
      if (on.kind === 'scene') setSceneProps(on.item, { [on.name]: text })
      else
        edit((s) => {
          const l = lineNow(s, on.item)
          return l ? setText(s, l, text) : null
        })
    }
    onClose()
  }
  if (!scene && !line) return null
  return (
    <div ref={box} className="words-on-picture">
      <textarea
        ref={area}
        aria-label={m.text}
        rows={many ? Math.min(5, Math.max(2, (text ?? now).split('\n').length)) : 1}
        value={text ?? now}
        onChange={(e) => {
          const v = many ? e.target.value : e.target.value.replace(/\n/g, ' ')
          setTyped(v)
          setDraft(on.kind === 'scene' ? { item: on.item, props: { [on.name]: v } } : { item: on.item, text: v })
        }}
        onBlur={() => finish(true)}
        onKeyDown={(e) => {
          e.stopPropagation()
          if (e.nativeEvent.isComposing) return
          if (e.key === 'Escape') finish(false)
          else if (e.key === 'Enter' && (!many || !e.shiftKey)) {
            e.preventDefault()
            finish(true)
          }
        }}
      />
      {many && <span className="words-on-picture-hint">{m.texts.newLine}</span>}
    </div>
  )
}
