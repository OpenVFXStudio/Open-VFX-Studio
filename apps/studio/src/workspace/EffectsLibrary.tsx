// The library's Effects: the presets and the effect pages there are (built in, kept, in this project), with a search. A
// click puts one on the clips selected (a double click no second one), a drag on the clip it is let go on; the
// inspector's Effects tab then has its settings.
import { useState, type DragEvent } from 'react'
import { PRESET_EFFECTS } from '@ovs/project'
import { addEffectToSelected, pictureClips } from '../effectAdd'
import { effectWords } from '../cardWords'
import { useEffectCatalog, type EffectCard } from '../effectCatalog'
import { useT } from '../i18n'
import { assetName } from '../media'
import { projectChoices } from '../panels/EffectsList'
import { agentBusy, useStudio } from '../store'
import { isCutCard } from '../timeline/cutPages'
import { carry, EFFECT_DRAG_TYPE } from '../timeline/incoming'
import { Skeleton } from '../ui/Skeleton'
import '../styles/library.css'

interface Choice {
  id: string
  title: string
  about: string
  use: Parameters<typeof addEffectToSelected>[0]
}

/** An effect can be put on a clip in the timeline by dragging it there. */
function give(e: DragEvent, c: Choice): void {
  e.dataTransfer.setData(EFFECT_DRAG_TYPE, c.id)
  e.dataTransfer.effectAllowed = 'copy'
  carry({ kind: 'effect', title: c.title, use: c.use })
}

export function EffectsLibrary() {
  const t = useT()
  const m = t.effects
  const lang = useStudio((s) => s.lang)
  const held = useStudio(agentBusy)
  // The names only: the list does not follow every edit of the clips.
  const onto = useStudio((s) => (s.selection.length ? pictureClips().length : 0))
  const { catalog, error } = useEffectCatalog()
  const [text, setText] = useState('')
  const page = (c: EffectCard): Choice => {
    const { title, about } = effectWords(c, lang)
    return { id: c.use, title, about, use: c }
  }
  const fine = (list: EffectCard[] | undefined) => (list ?? []).filter((c) => !c.error).map(page)
  const words = text.normalize('NFC').toLowerCase().split(/\s+/).filter(Boolean)
  const found = (list: Choice[]) =>
    list.filter((c) => words.every((w) => `${c.title} ${c.about}`.normalize('NFC').toLowerCase().includes(w))).sort((a, b) => a.title.localeCompare(b.title, lang))
  const groups = [
    { name: m.builtIn, list: found([...PRESET_EFFECTS.map((k): Choice => ({ id: k, title: m.name[k], about: m.about[k], use: k })), ...fine(catalog?.builtin)]) },
    { name: m.kept, list: found(fine(catalog?.kept.filter((c) => !isCutCard(c)))) },
    { name: m.inProject, list: found(catalog ? projectChoices(catalog).map(page) : []) },
  ].filter((g) => g.list.length > 0)
  const describe = () => {
    const st = useStudio.getState()
    const clip = pictureClips()[0]
    const asset = clip && st.project?.assets[clip.asset]
    st.askAgent(asset ? m.describeDraft(assetName(asset)) : m.describeAny)
  }
  return (
    <div className="lib-list">
      <div className="media-head">
        <button type="button" title={m.describeHint} onClick={describe}>
          {m.describeNew}
        </button>
      </div>
      <input type="search" aria-label={m.search} placeholder={m.search} value={text} onChange={(e) => setText(e.target.value)} />
      {onto === 0 && <p className="lib-note">{m.selectFirst}</p>}
      {groups.map((g) => (
        <section key={g.name} aria-label={g.name}>
          <h3>{g.name}</h3>
          <ul>
            {g.list.map((c) => (
              <li key={c.id}>
                <button type="button" className="lib-row" aria-label={m.addOne(c.title)} title={c.about || undefined} disabled={held} draggable={!held} onDragStart={(e) => give(e, c)} onClick={(e) => e.detail < 2 && void addEffectToSelected(c.use)}>
                  <span className="lib-name">{c.title}</span>
                  {c.about && <span className="lib-about">{c.about}</span>}
                </button>
              </li>
            ))}
          </ul>
        </section>
      ))}
      {!catalog && (error ? <p className="lib-note">{m.listFailed}</p> : <Skeleton label={m.loadingList} />)}
      {catalog && groups.length === 0 && <p className="lib-note">{t.media.noneFound}</p>}
    </div>
  )
}
