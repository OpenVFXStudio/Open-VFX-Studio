// The inspector, on the right: what is selected on the timeline, in tabs. With no item selected it shows what else is
// chosen (a transition), else the project. A
// tab that does not fit the item stays where it is, greyed, so the tabs never move; the one the user chose comes back
// with the next item it fits. What the tabs hold: PropertiesPanel's sections, the masks and compositing (VfxPanel), and
// the parts of panels.tsx.
import { useEffect, useRef, useState } from 'react'
import { itemEnd } from '@ovs/project'
import { useT } from '../i18n'
import { assetName } from '../media'
import { EmptyState } from '../panels/EmptyState'
import { Thumb } from '../panels/MediaPanel'
import { BlurSettings, VfxPanel } from '../panels/VfxPanel'
import { PropertiesPanel, Section, useFolds } from '../panels/PropertiesPanel'
import { SHOW_PROPERTIES } from '../panels/showProperties'
import { useStudio, type StudioState } from '../store'
import { useInspected, type Inspected } from './inspected'
import { OnlyThis } from './OnlyThis'
import { useOrbRoom } from './orbRoom'
import { INSPECTOR, INSPECTOR_TABS } from './panels'
import { ProjectInfo } from './ProjectInfo'
import { shownIn, type BaseTab, type InspectorSection } from './registry'
import { openInspector, useWorkspace } from './state'

export const INSPECTOR_ID = 'inspector-panel'
const BASE: readonly BaseTab[] = ['video', 'effects', 'colour', 'sound', 'speed']
/** The tab that holds each of PropertiesPanel's sections (showProperties.ts asks for them by name). */
const TAB_OF: Record<string, BaseTab> = { position: 'video', crop: 'video', flip: 'video', blend: 'video', effects: 'effects', speed: 'speed', colour: 'colour', sound: 'sound' }

/** Whether a tab of our own has something for the item. */
function fits(tab: BaseTab, is: Inspected): boolean {
  const clip = is.item.type === 'clip'
  if (tab === 'video') return is.picture || is.item.type === 'blur'
  if (tab === 'effects' || tab === 'colour') return is.looks
  if (tab === 'sound') return clip && is.sound
  return clip && (is.asset?.kind === 'video' || is.asset?.kind === 'audio')
}

/** The parts' sections there are now, made again only when one comes or goes. */
function useExtras(): InspectorSection[] {
  const ids = useStudio((s) => shownIn(INSPECTOR, s).map((x) => x.id).join(' ')).split(' ')
  return INSPECTOR.filter((x) => ids.includes(x.id))
}

export function Inspector() {
  const m = useT()
  const open = useWorkspace((s) => s.inspectorOpen)
  const chosen = useWorkspace((s) => s.inspectorTab)
  const setTab = useWorkspace((s) => s.setInspectorTab)
  const is = useInspected()
  const extras = useExtras()
  const own = useStudio((s) => shownIn(INSPECTOR_TABS, s).map((x) => x.id).join(' ')).split(' ')
  const body = useOrbRoom<HTMLDivElement>('scroll', is === null)
  // A section asked for from elsewhere opens the inspector at its tab (PropertiesPanel brings the section into sight).
  useEffect(() => {
    const show = (e: Event) => {
      const section = (e as CustomEvent<string | null>).detail ?? null
      const tab = section === null ? undefined : (TAB_OF[section] ?? INSPECTOR.find((x) => x.id === section)?.tab)
      openInspector(tab ?? useWorkspace.getState().inspectorTab)
    }
    window.addEventListener(SHOW_PROPERTIES, show)
    return () => window.removeEventListener(SHOW_PROPERTIES, show)
  }, [])
  // Another item, or another tab: from its top.
  const id = is?.item.id ?? null
  const first = useRef(true)
  useEffect(() => {
    if (!first.current && body.current) body.current.scrollTop = 0
    first.current = false
  }, [id, chosen])
  if (!open) return null
  const tabs = [
    ...INSPECTOR_TABS.filter((t) => own.includes(t.id)).map((t) => ({ id: t.id, name: t.name(m), on: true })),
    ...BASE.map((t) => ({ id: t as string, name: m.workspace.tabs[t], on: is !== null && (fits(t, is) || extras.some((x) => x.tab === t)) })),
  ]
  /** Something is chosen that is no item. */
  const alone = is === null ? tabs.find((t) => own.includes(t.id)) : undefined
  const tab = tabs.find((t) => t.id === chosen && t.on) ?? tabs.find((t) => t.on)
  return (
    <section id={INSPECTOR_ID} data-testid="properties-panel" data-panel="inspector" className="panel inspector" aria-label={m.workspace.inspector}>
      {is === null ? (
        <>
          <header className="panel-head">
            <h2>{alone?.name ?? m.workspace.project}</h2>
          </header>
          <div ref={body} className="props-body scroll-area">
            {!alone && <ProjectInfo />}
            <Extras of={alone?.id ?? 'project'} extras={extras} />
          </div>
        </>
      ) : (
        <>
          <Head is={is} />
          {tab && (
            <div role="tablist" aria-label={m.workspace.inspector} className="insp-tabs">
              {tabs.map((t) => (
                <button key={t.id} type="button" role="tab" id={`insp-tab-${t.id}`} aria-selected={t.id === tab.id} aria-controls="insp-body" title={t.name} disabled={!t.on} onClick={() => setTab(t.id)}>
                  {t.name}
                </button>
              ))}
            </div>
          )}
          <div ref={body} id="insp-body" className="props-body scroll-area" {...(tab ? { role: 'tabpanel', 'aria-labelledby': `insp-tab-${tab.id}` } : {})}>
            {tab ? <Body tab={tab.id} is={is} extras={extras} /> : <EmptyState icon="sliders" text={m.workspace.nothingToSet} />}
          </div>
        </>
      )}
    </section>
  )
}

function Body({ tab, is, extras }: { tab: string; is: Inspected; extras: InspectorSection[] }) {
  const base = (BASE as readonly string[]).includes(tab) && fits(tab as BaseTab, is) ? (tab as BaseTab) : null
  return (
    <>
      <Extras of={tab} extras={extras} first />
      {base === 'effects' && <OnlyThis of="looks" />}
      {base === 'video' && is.item.type === 'blur' ? <BlurSettings item={is.item} sequence={is.sequence.id} /> : base && <PropertiesPanel tab={base} />}
      {base === 'effects' && is.item.type === 'clip' && <VfxPanel />}
      <Extras of={tab} extras={extras} />
    </>
  )
}

/** The parts' sections of a tab (`first`: those that stand before the tab's own rows). */
function Extras({ of, extras, first = false }: { of: string; extras: InspectorSection[]; first?: boolean }) {
  const m = useT()
  const folds = useFolds()
  const mine = extras.filter((x) => x.tab === of && (x.first ?? false) === first)
  if (mine.length === 0) return null
  return (
    <div className="props-panel">
      {mine.map((x) =>
        x.bare ? (
          <section key={x.id} data-section={x.id} aria-label={x.name(m)}>
            <x.component />
          </section>
        ) : (
          <Section key={x.id} title={x.name(m)} {...folds.of(x.id, x.folded ?? false)}>
            {x.alone && <OnlyThis of={x.alone} />}
            <x.component />
          </Section>
        ),
      )}
    </div>
  )
}

const clock = (frames: number, fps: number): string => {
  const s = frames / fps
  const whole = Math.floor(s + 1e-6)
  return `${Math.floor(whole / 60)}:${String(whole % 60).padStart(2, '0')}.${Math.floor((s - whole) * 10 + 1e-6)}`
}

const shownName = (is: Inspected): string | null => {
  const { item } = is
  if (item.type === 'clip') return is.asset ? assetName(is.asset) : item.asset
  if (item.type === 'scene') return item.src.split('/').pop()!.replace(/\.[^.]+$/, '')
  if (item.type === 'caption') return item.text
  if (item.type === 'sequence') return useStudio.getState().sequences.get(item.sequence)?.name ?? null
  return null
}

/** What is selected: its picture, name, kind and time, and whether the playhead is on it. */
function Head({ is }: { is: Inspected }) {
  const m = useT()
  const more = useStudio((s) => s.selection.length - 1)
  const { item } = is
  const end = itemEnd(item)
  // In timeline frames: frames just off a slowed clip round to its end key times.
  const on = useStudio((s: StudioState) => s.playhead >= item.start && s.playhead < end)
  const kind = item.type === 'clip' ? m.workspace.kind[is.asset?.kind ?? 'video'] : m.workspace.kind[item.type]
  const name = shownName(is) ?? kind
  const fps = is.project.fps
  return (
    <header className="insp-head">
      {is.asset && is.asset.kind !== 'audio' ? <Thumb asset={is.asset} /> : <span className={`insp-swatch kind-${item.type === 'clip' ? 'sound' : item.type}`} aria-hidden="true" />}
      <div className="insp-what">
        <div className="insp-name">
          <span title={name}>{name}</span>
          {more > 0 && (
            <span className="insp-more" title={m.workspace.moreSelected(more)}>
              +{more}
            </span>
          )}
        </div>
        <div className="insp-meta">
          {/* In the place of its times, so that nothing moves. A look goes on every caption that is selected. */}
          {more > 0 && item.type !== 'caption' ? (
            <span>{m.workspace.onlyThis}</span>
          ) : (
            <span>
              {kind} · {clock(item.start, fps)} – {clock(end, fps)}
            </span>
          )}
          {!on && (
            <span className="props-off" title={m.properties.offItemWhy}>
              {m.properties.offItem}
            </span>
          )}
        </div>
      </div>
    </header>
  )
}
