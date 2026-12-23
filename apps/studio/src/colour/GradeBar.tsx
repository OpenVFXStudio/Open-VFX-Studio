// What is done with a whole grade (pro editor, stage 4): before/after, copy it, put it on the selected clips, match the
// clip to another, take it all away.
import { useEffect, useState } from 'react'
import { create } from 'zustand'
import type { Color } from '@ovs/project'
import { api } from '../api'
import { plainError } from '../errors'
import { useT } from '../i18n'
import { assetName } from '../media'
import { useStudio } from '../store'
import { ContextMenu, menuAtAnchor, type MenuAt } from '../ui/ContextMenu'
import { Leave } from '../ui/Leave'
import { anyHas, colourClip, colours, hasPicture, useColourClip, type ColourTools } from './clip'
import { clearPatch, COLOUR_KEYS, gradeCopy, isPlain, pasteOps, type ColorPatch } from './edit'
import { showBefore, useColourLive } from './live'
import '../styles/colour.css'
import { timeCode } from '../timeline/time'

/** The grade copied last, for this window. */
export const useCopiedGrade = create<{ color: Color | null }>(() => ({ color: null }))

/** The most clips the Match menu lists, nearest first. */
const MATCH_MAX = 24

export function GradeBar() {
  const m = useT()
  const c = useColourClip()
  const copied = useCopiedGrade((s) => s.color)
  const before = useColourLive((s) => s.before)
  const selected = useStudio((s) => s.selection.length)
  const [menu, setMenu] = useState<MenuAt | null>(null)
  const [matching, setMatching] = useState(false)
  /** What the last copy or match came to, one line under the buttons. */
  const [said, setSaid] = useState<{ text: string; bad?: true } | null>(null)
  const id = c?.item.id
  // Another clip, or the tab closed: the picture is whole again.
  useEffect(() => {
    setSaid(null)
    return () => showBefore(null)
  }, [id])
  if (!c) return null
  const color = c.item.color
  const plain = isPlain(color)
  const off = before === c.item.id

  const copy = () => {
    useCopiedGrade.setState({ color: gradeCopy(color, c.keyFrame) })
    setSaid({ text: m.colour.copied })
  }
  const paste = () => {
    if (!copied) return
    const s = useStudio.getState()
    void s.applyLocal(pasteOps(c.sequence, s.selection, copied, hasPicture(s)), m.colour.pasteName)
    setSaid(null)
  }
  const match = async (to: string) => {
    setMatching(true)
    setSaid(null)
    try {
      const r = await api.post<{ color: ColorPatch }>('/api/colour/match', { sequence: c.sequence.id, item: c.item.id, to, ...(c.onItem ? { at: c.playhead } : {}) })
      const now = colourClip(useStudio.getState())
      if (now?.item.id !== c.item.id) return
      const patch = Object.fromEntries(Object.entries(r.color).filter(([k, v]) => v !== null || now.item.color?.[k as keyof Color] !== undefined)) as ColorPatch
      if (Object.keys(patch).length) c.sendOne(patch)
      else setSaid({ text: m.colour.matchedAlready })
    } catch (e) {
      setSaid({ text: m.colour.matchFailed(plainError(e, m)), bad: true })
    } finally {
      setMatching(false)
    }
  }
  const others = menu ? matchable(c) : []
  return (
    <div className="colour-bar">
      <div className="colour-bar-row">
        <button type="button" aria-pressed={off} className={off ? 'prop-toggle on' : 'prop-toggle'} disabled={plain && !off} title={m.colour.beforeHelp} onClick={() => showBefore(off ? null : c.item.id)}>
          {m.colour.before}
        </button>
        <button type="button" disabled={plain} title={m.colour.copyHelp} onClick={copy}>
          {m.colour.copy}
        </button>
        <button type="button" disabled={!copied || c.held} title={m.colour.pasteHelp(selected)} onClick={paste}>
          {m.colour.paste}
        </button>
        <button type="button" aria-haspopup="menu" aria-expanded={menu !== null} disabled={c.held || matching || c.item.type !== 'clip' || c.item.color?.pick !== undefined} title={m.colour.matchHelp} onClick={(e) => setMenu(menuAtAnchor(e.currentTarget))}>
          {matching ? m.colour.matching : m.colour.match}
        </button>
        <button type="button" disabled={(plain && !anyHas(c, COLOUR_KEYS)) || c.held} title={m.colour.resetAllHelp} onClick={() => c.send(clearPatch(color, COLOUR_KEYS, colours(c)), { how: 'clear' })}>
          {m.colour.resetAll}
        </button>
      </div>
      {said && (
        <p role={said.bad ? 'alert' : 'status'} className={said.bad ? 'colour-bad' : 'colour-hint'}>
          {said.text}
        </p>
      )}
      <Leave>
        {menu && (
          <ContextMenu
            at={menu}
            label={m.colour.match}
            items={
              others.length
                ? others.map((o) => ({ id: o.id, label: o.name, shortcut: timeCode(o.start, o.fps), run: () => void match(o.id) }))
                : [{ id: 'none', label: m.colour.noOther, disabled: true, run: () => undefined }]
            }
            onClose={() => setMenu(null)}
          />
        )}
      </Leave>
    </div>
  )
}

/** The sequence's other clips with a picture, nearest in time first. */
function matchable(c: ColourTools): { id: string; name: string; start: number; fps: number }[] {
  const s = useStudio.getState()
  const fps = s.project?.fps ?? 30
  return c.sequence.tracks
    .filter((t) => t.kind === 'video')
    .flatMap((t) => t.items)
    .flatMap((i) => (i.type === 'clip' && i.id !== c.item.id && hasPicture(s)(i) ? [{ id: i.id, name: assetName(s.project!.assets[i.asset]!), start: i.start, fps }] : []))
    .sort((a, b) => Math.abs(a.start - c.item.start) - Math.abs(b.start - c.item.start))
    .slice(0, MATCH_MAX)
}
