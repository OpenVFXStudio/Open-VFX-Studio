// "Needs model" (DESIGN.md §5): the mark beside a tool that has no model here, and the one card it opens: what is needed,
// how large it is, its licence, whether it runs on this PC. The main button hands the user's agent a written request; the
// library is open to install by hand; another tool that needs no model stands beside them when the caller names one.
// Nothing is downloaded from here.
import { useEffect, useRef, useState } from 'react'
import { api } from '../api'
import { downloadText } from '../downloadSize'
import { t as words, useT } from '../i18n'
import { formats } from '../i18n/format'
import type { StoreCard } from '../panels/ModelStore'
import { useAgentConnected } from '../panels/ModelStore'
import { openModelIn } from '../recipes'
import { useStudio } from '../store'
import { Backdrop } from '../ui/Backdrop'
import { Leave } from '../ui/Leave'
import { LicenceBadge, labelOf, licenceName } from '../ui/LicenceBadge'
import { closeNeedsModel, doesJob, openNeedsModel, olderFor, useHasModel, useNeeds, type Need } from './state'
import '../styles/needs.css'

/** The mark beside a tool's button while no installed model does its job; a press opens the card. */
export function NeedsModelMark({ need }: { need: Need }) {
  const m = useT()
  if (useHasModel(need.job) !== false) return null
  return (
    <button type="button" className="needs-mark" aria-label={m.needs.markOf(need.tool)} onClick={() => openNeedsModel(need)}>
      {m.needs.mark}
    </button>
  )
}

/** How well a model suits this PC, the best 0: one for the graphics card there is, one that needs none, one that runs
 *  slowly here, one that does not run. */
const suits = ({ verdict: { status, reasons } }: StoreCard): number => {
  const gpu = reasons.gpu as StoreCard['verdict']['reasons']['gpu'] | undefined
  if (status === 'unsupportedHere' || status === 'unsupportedModel' || status === 'tooBig') return 3
  if (!gpu?.needGb) return 1
  return gpu.fit === 'fits' ? 0 : 2
}

/** The library's model for `need`: the one the core named, else the verified one for the job that suits this PC best. */
const pick = (cards: StoreCard[], need: Need) =>
  cards.find((c) => c.id === need.model) ?? cards.filter((c) => c.source === 'verified' && doesJob(c.capabilities, need.job)).sort((a, b) => suits(a) - suits(b))[0]

/** What the agent is asked for: the job, with the model the library knows for it, else this PC and where the contract is.
 *  Our own collection of models comes first either way. */
export function requestFor(need: Need, card: Pick<StoreCard, 'id' | 'name'> | undefined): string {
  const m = words()
  const project = useStudio.getState().project?.name ?? ''
  // The library's own does the job at once; the card still names the older ones.
  if (card) return m.needs.request(card.name, card.id, need.job, need.tool, project)
  const older = olderFor(useNeeds.getState().models, need.job)
  const ids = formats().list(older.map((o) => o.id))
  const more = older.length ? ` ${m.needs.requestOlder(ids, need.job)}` : ''
  const gpu = useNeeds.getState().gpu
  const pc = gpu && gpu.vramGb > 0 ? `${gpu.name}, ${formats().gb(Math.round(gpu.vramGb))}` : m.needs.noGpu
  return m.needs.requestFind(kindOf(need.job), need.job, need.tool, project, pc) + more
}

const kindOf = (job: string): string => {
  const { kind, kindOther } = words().needs
  return Object.hasOwn(kind, job) ? kind[job as keyof typeof kind] : kindOther
}

/** The card, once in the layout. */
export function NeedsModelCard() {
  const need = useNeeds((s) => s.need)
  return <Leave>{need && <Card key={`${need.job} ${need.model ?? ''}`} need={need} />}</Leave>
}

function Card({ need }: { need: Need }) {
  const m = useT()
  const connected = useAgentConnected()
  // Also reads this PC for the request.
  useHasModel(need.job)
  const older = olderFor(useNeeds((s) => s.models), need.job)
  const [card, setCard] = useState<StoreCard | null | undefined>(null)
  const main = useRef<HTMLButtonElement>(null)
  const dialog = useRef<HTMLDivElement>(null)
  const back = useRef<Element | null>(null)
  useEffect(() => {
    back.current = document.activeElement
    // The main button takes the keyboard once it can be pressed.
    dialog.current?.focus()
    let live = true
    api
      .get<{ cards?: StoreCard[] }>('/api/models/store?noHf=1')
      .then((r) => live && setCard(pick(r.cards ?? [], need)))
      .catch(() => live && setCard(undefined))
    return () => {
      live = false
    }
  }, [])
  useEffect(() => {
    if (card !== null && document.activeElement === dialog.current) main.current?.focus()
  }, [card])
  const close = () => {
    closeNeedsModel()
    ;(back.current as HTMLElement | null)?.focus?.()
  }
  // The agent window opens over the studio, not over this card.
  const ask = () => {
    closeNeedsModel()
    useStudio.getState().askAgent(requestFor(need, card ?? undefined))
  }
  const other = need.other
  return (
    <Backdrop onClose={close}>
      <div
        ref={dialog}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-labelledby="needs-title"
        className="dialog confirm needs-card"
        onKeyDown={(e) => {
          if (e.key !== 'Escape') return
          e.stopPropagation()
          close()
        }}
      >
        <div className="dialog-body scroll-area">
          <h2 id="needs-title">{m.needs.title(need.tool)}</h2>
          {card === null ? (
            <p className="muted">{m.needs.reading}</p>
          ) : card ? (
            <>
              <p className="needs-name">{card.name}</p>
              <p className="needs-facts">
                <span>{downloadText(card)}</span>
                <span>{licenceName(card.license, m)}</span>
                <LicenceBadge label={labelOf(card.license, card.commercial, card.label)} />
                <span className={`store-status is-${card.verdict.status}`}>{m.modelStore.status[card.verdict.status]}</span>
              </p>
            </>
          ) : (
            <p>{kindOf(need.job)}</p>
          )}
          {card !== null && older.length > 0 && <p className="needs-older">{m.needs.older(formats().list(older.map((o) => o.name)))}</p>}
        </div>
        <div className="confirm-actions">
          <button
            type="button"
            className="link needs-library"
            onClick={() => {
              closeNeedsModel()
              openModelIn(card?.name ?? '')
            }}
          >
            {m.needs.library}
          </button>
          <button type="button" onClick={close}>
            {m.needs.close}
          </button>
          {other && (
            <button
              type="button"
              onClick={() => {
                closeNeedsModel()
                other.run()
              }}
            >
              {other.name}
            </button>
          )}
          <button ref={main} type="button" className="primary" disabled={card === null} onClick={ask}>
            {connected ? m.needs.ask : m.needs.connect}
          </button>
        </div>
      </div>
    </Backdrop>
  )
}
