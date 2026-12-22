// The model library's Add-ons section (plan 2c, Task 10): LoRAs, ControlNets and IP-Adapters for one installed model.
// A family picker, a kind filter and a search; then what is installed, what OVS verified, and what Hugging Face has.
// Install here is the user's own yes (an agent's request goes to the approvals instead); Remove asks first. An adult
// add-on is never asked for: the core leaves it out unless Settings shows them, and an installed one shows as a
// hidden card with Remove only.
import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react'
import { api, ApiError, getToken } from '../api'
import { plainError } from '../errors'
import { useT, type Messages } from '../i18n'
import { formats } from '../i18n/format'
import { useFolderChanges } from '../modelsFolder'
import { HUMAN, useStudio, type Job } from '../store'
import { hasPickers, pick } from '../desktop'
import { LicenceBadge, type Label } from '../ui/LicenceBadge'
import { askConfirm } from '../ui/ConfirmDialog'
import { Skeleton } from '../ui/Skeleton'
import { EmptyState } from './EmptyState'

export type AddonKind = 'lora' | 'controlnet' | 'ipadapter'
/** A card of `GET /api/addons/hf` (`{cards, hfFailed}`; crates/ovs-core/src/models/addon_store.rs `AddonCard`). */
export type AddonCard = {
  id: string
  repo?: string
  name: string
  kind: AddonKind
  label: Label
  licence: string
  licenceName?: string
  files: string[]
  choices: string[]
  bytes: number
  downloads?: number
  adult: boolean
  gated: boolean
  verified: boolean
  installed: boolean
  page: string
  why?: string
  trigger?: string[]
}
/** `GET /api/addons`: an installed record (with its label), or the bare card of a hidden adult one. */
export type InstalledAddon = Partial<AddonCard> & {
  id: string
  kind: AddonKind
  installed: boolean
  hidden?: boolean
  blocked?: string
  bytes?: number
  page?: string
  /** An installed record: the file name of its saved picture. */
  preview?: string
  base?: string[]
  /** A ControlNet's diffusers class, and a union one's control modes. */
  class?: string
  modes?: string[]
}
/** What a family model takes (`GET /api/models`, `addons`): its base models and the kinds. */
export type Support = { base: string[]; lora: boolean; controlnet: boolean; ipadapter: boolean }
export type Family = { id: string; name: string; support: Support }
const takes = (f: Family | undefined, k: AddonKind) => !!f && f.support[k]
export const fitsFamily = (a: InstalledAddon, f: Family | undefined) =>
  !!f && takes(f, a.kind) && (a.base ?? []).some((b) => f.support.base.some((x) => x.toLowerCase() === b.toLowerCase()))
const KINDS: ('all' | AddonKind)[] = ['all', 'lora', 'controlnet', 'ipadapter']
const LICENCES = ['unknown', 'apache-2.0', 'mit', 'creativeml-openrail-m', 'openrail++', 'cc-by-4.0', 'cc-by-nc-4.0']

/** A core refusal in the user's language. */
export function addonRefusal(e: unknown, m: Messages): string {
  if (!(e instanceof ApiError)) return plainError(e, m)
  const say = (k: string) => (Object.hasOwn(m.addons.refusal, k) ? m.addons.refusal[k] : undefined)
  const why = (e.error as { whyCode?: string }).whyCode
  return (e.error.code === 'AddonRefused' && why ? say(why) : undefined) ?? say(e.error.code) ?? plainError(e, m)
}

/** Pictures being fetched at most this many at a time (a search shows many cards, as in the store's inspections). */
export const PREVIEWS_AT_ONCE = 4
let active = 0
const waiting: (() => void)[] = []
/** Waits for a turn; the returned function gives it back. `cancel` drops a wait that has not had its turn. */
function turn(): { ready: Promise<void>; done: () => void } {
  let granted = false
  let wake!: () => void
  const ready = new Promise<void>((res) => (wake = res))
  const take = () => {
    granted = true
    active += 1
    wake()
  }
  if (active < PREVIEWS_AT_ONCE) take()
  else waiting.push(take)
  return {
    ready,
    done: () => {
      const i = waiting.indexOf(take)
      if (i >= 0) waiting.splice(i, 1)
      if (!granted) return
      granted = false
      active -= 1
      waiting.shift()?.()
    },
  }
}

/** A picture only the API token can fetch, as a blob URL: fetched once its slot (`ref`) comes into view, four at a time,
 *  aborted when it goes away, and let go (revoked) when the route changes or the slot unmounts. */
export function usePreview(route: string | undefined): { src: string | null; ref: (el: HTMLElement | null) => void; waiting: boolean } {
  const [src, setSrc] = useState<string | null>(null)
  // The route whose picture could not be had (no picture, or the fetch failed): its slot stops waiting.
  const [none, setNone] = useState<string | null>(null)
  const [el, setEl] = useState<HTMLElement | null>(null)
  const [seen, setSeen] = useState(false)
  // Where nothing tells what is in view (tests), the picture is fetched at once.
  const lazy = typeof IntersectionObserver !== 'undefined'
  useEffect(() => {
    setSeen(false)
    if (!route || !lazy || !el) return
    const io = new IntersectionObserver((es) => es.forEach((e) => e.isIntersecting && setSeen(true)), { rootMargin: '200px' })
    io.observe(el)
    return () => io.disconnect()
  }, [route, el, lazy])
  const go = !!route && (seen || !lazy)
  useEffect(() => {
    if (!go || !route || typeof URL.createObjectURL !== 'function') return
    let live = true
    let made: string | null = null
    const ctl = new AbortController()
    const t = turn()
    void t.ready
      .then(() => (live ? fetch(route, { headers: { authorization: `Bearer ${getToken() ?? ''}` }, signal: ctl.signal }) : null))
      .then((r) => (r && r.ok ? r.blob() : null))
      .then((blob) => {
        if (!live) return
        if (!blob) return setNone(route)
        made = URL.createObjectURL(blob)
        setSrc(made)
      })
      .catch(() => live && setNone(route))
      .finally(() => t.done())
    return () => {
      live = false
      ctl.abort()
      t.done()
      if (made) URL.revokeObjectURL(made)
      setSrc(null)
    }
  }, [go, route])
  return { src, ref: setEl, waiting: !!route && !src && none !== route }
}
export const previewRoute = (repo: string) => `/api/addons/hf/preview?repo=${encodeURIComponent(repo)}`

export function AddonPreview({ route, name }: { route?: string; name: string }) {
  const m = useT().addons
  const { src, ref, waiting } = usePreview(route)
  if (!route) return null
  return (
    <div ref={ref} className={waiting ? 'addon-preview-slot sweep' : 'addon-preview-slot'}>
      {src && <img className="addon-preview loaded" src={src} alt={m.preview(name)} />}
    </div>
  )
}

const toast = (s: string) => useStudio.getState().showToast(s)

function Card({
  c,
  installing,
  onInstall,
  onRemove,
  children,
}: {
  c: AddonCard | InstalledAddon
  installing?: Job
  onInstall?: (c: AddonCard, file?: string) => void
  onRemove?: (c: InstalledAddon) => void
  children?: ReactNode
}) {
  const m = useT().addons
  const [file, setFile] = useState('')
  const hidden = (c as InstalledAddon).hidden
  if (hidden)
    return (
      <li className="store-card addon-card" data-testid="addon-card" data-id={c.id}>
        <div className="store-card-head">
          <span className="store-card-name">{m.hidden}</span>
          <span className="addon-kind">{m.kinds[c.kind]}</span>
        </div>
        {!!c.bytes && (
          <p className="store-meta">
            <span>{m.size(c.bytes)}</span>
          </p>
        )}
        {(c as InstalledAddon).blocked && <p className="store-error">{m.blocked}</p>}
        <div className="store-actions">
          <span className="spacer" />
          <button type="button" onClick={() => onRemove?.(c as InstalledAddon)}>
            {m.remove}
          </button>
        </div>
      </li>
    )
  const card = c as AddonCard
  const blocked = (c as InstalledAddon).blocked || card.why === 'blocked'
  const choose = card.choices?.length > 0 && card.files.length === 0
  const whyText = card.why && card.why !== 'blocked' ? (Object.hasOwn(m.why, card.why) ? m.why[card.why] : card.why) : null
  const can = !card.installed && !whyText && !blocked && (!choose || file !== '')
  return (
    <li className="store-card addon-card" data-testid="addon-card" data-id={c.id}>
      <div className="store-card-head">
        <span className="store-card-name">{c.name}</span>
        <span className="addon-kind">{m.kinds[c.kind]}</span>
      </div>
      <AddonPreview
        route={
          card.installed
            ? (c as InstalledAddon).preview
              ? `/api/addons/${encodeURIComponent(c.id)}/preview`
              : undefined
            : card.repo
              ? previewRoute(card.repo)
              : undefined
        }
        name={card.name}
      />
      <p className="store-licence">{card.label && <LicenceBadge label={card.label} />}</p>
      {blocked && <p className="store-error">{m.blocked}</p>}
      {whyText && <p className="store-error">{whyText}</p>}
      {(card.adult || card.gated) && (
        <p className="store-meta">
          {card.adult && <span>{m.adult}</span>}
          {card.gated && <span>{m.gated}</span>}
        </p>
      )}
      <p className="store-meta">
        {card.bytes > 0 && <span>{m.size(card.bytes)}</span>}
        {card.downloads != null && <span>{m.downloads(card.downloads)}</span>}
        {card.trigger && card.trigger.length > 0 && <span>{m.trigger(formats().list(card.trigger))}</span>}
        {card.page && (
          <a href={card.page} target="_blank" rel="noopener noreferrer">
            {m.source}
          </a>
        )}
      </p>
      {children}
      {choose && !card.installed && (
        <label className="addon-pick">
          <span>{m.file}</span>
          <select aria-label={m.file} value={file} onChange={(e) => setFile(e.target.value)}>
            <option value="">{m.pickFile}</option>
            {card.choices.map((f) => (
              <option key={f} value={f}>
                {f}
              </option>
            ))}
          </select>
        </label>
      )}
      <div className="store-actions">
        <span className="spacer" />
        {installing ? (
          <span className="store-installing">{m.installing(Math.round(installing.progress * 100))}</span>
        ) : card.installed || (c as InstalledAddon).installed ? (
          <>
            <span className="store-badge verified">{m.installedMark}</span>
            {onRemove && (
              <button type="button" onClick={() => onRemove(c as InstalledAddon)}>
                {m.remove}
              </button>
            )}
          </>
        ) : (
          <button type="button" disabled={!can} onClick={() => onInstall?.(card, choose ? file : undefined)}>
            {m.install}
          </button>
        )}
      </div>
    </li>
  )
}

/** Adds a LoRA file from this computer: its path, the family it is for and its licence. */
function AddFile({ family, picked, onDone, onClose }: { family: string; picked?: string; onDone: () => void; onClose: () => void }) {
  const m = useT()
  const a = m.addons
  const [path, setPath] = useState(picked ?? '')
  const [licence, setLicence] = useState('unknown')
  const [busy, setBusy] = useState(false)
  const submit = async () => {
    setBusy(true)
    try {
      await api.post('/api/addons/import', {
        path: path.trim(),
        kind: 'lora',
        family,
        ...(licence !== 'unknown' ? { licence } : {}),
        actor: HUMAN,
      })
      onDone()
      onClose()
    } catch (e) {
      toast(addonRefusal(e, m))
      setBusy(false)
    }
  }
  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label={a.addTitle}
      className="store-confirm addon-add"
      onKeyDown={(e) => e.key === 'Escape' && (e.stopPropagation(), onClose())}
    >
      <h3>{a.addTitle}</h3>
      <p className="muted">{a.addHint}</p>
      {picked ? (
        <p className="addon-picked" title={picked}>
          {picked}
        </p>
      ) : (
        <label>
          <span>{a.path}</span>
          <input aria-label={a.path} autoFocus value={path} onChange={(e) => setPath(e.target.value)} />
        </label>
      )}
      <p>
        {a.kind}: <strong>{a.kinds.lora}</strong>
      </p>
      <label>
        <span>{a.licence}</span>
        <select aria-label={a.licence} autoFocus={!!picked} value={licence} onChange={(e) => setLicence(e.target.value)}>
          {LICENCES.map((l) => (
            <option key={l} value={l}>
              {a.licences[l]}
            </option>
          ))}
        </select>
      </label>
      <div className="actions">
        <button type="button" className="primary" disabled={busy || !path.trim()} onClick={() => void submit()}>
          {a.add}
        </button>
        <button type="button" onClick={onClose}>
          {a.cancel}
        </button>
      </div>
    </div>
  )
}

type Hf = { cards: AddonCard[]; failed: boolean } | null

/** The Add-ons section. `onModels`: the empty state's way to the Models section. */
export function AddonStore({ onModels, start }: { onModels: () => void; /** Opened on a family, kind and search. */ start?: { family?: string; kind?: AddonKind; q?: string } }) {
  const m = useT()
  const a = m.addons
  const [families, setFamilies] = useState<Family[] | null>(null)
  const [family, setFamily] = useState(start?.family ?? '')
  const [kind, setKind] = useState<'all' | AddonKind>(start?.kind ?? 'all')
  const [typed, setTyped] = useState(start?.q ?? '')
  const [q, setQ] = useState(start?.q ?? '')
  const [hf, setHf] = useState<Hf>(null)
  const [installed, setInstalled] = useState<InstalledAddon[]>([])
  const [tick, setTick] = useState(0)
  const [adding, setAdding] = useState<{ picked?: string } | null>(null)
  const lang = useStudio((st) => st.lang)
  const jobs = useStudio((s) => s.jobs)
  const ended = useStudio((s) => s.jobs.filter((j) => j.kind === 'install-addon' && (j.state === 'done' || j.state === 'failed')).length) + useFolderChanges()
  const again = useCallback(() => setTick((n) => n + 1), [])
  const current = families?.find((f) => f.id === family)
  // A kind the picked family does not take is All.
  const kindNow: 'all' | AddonKind = kind === 'all' || takes(current, kind) ? kind : 'all'

  // The installed models that are families (the ones add-ons are made for).
  useEffect(() => {
    let live = true
    api
      .get<{
        models: {
          id: string
          name: string
          family?: string | null
          installed: boolean
          addons?: Support
        }[]
      }>('/api/models')
      .then((r) => {
        if (!live) return
        const seen = new Set<string>()
        const list: Family[] = []
        for (const x of r.models ?? [])
          if (x.installed && x.family && x.addons && (x.addons.lora || x.addons.controlnet || x.addons.ipadapter) && !seen.has(x.family))
            (seen.add(x.family), list.push({ id: x.family, name: x.name, support: x.addons }))
        setFamilies(list)
        setFamily((f) => (list.some((x) => x.id === f) ? f : (list[0]?.id ?? '')))
      })
      .catch(() => live && setFamilies([]))
    return () => {
      live = false
    }
  }, [ended])
  useEffect(() => {
    const t = setTimeout(() => setQ(typed), 300)
    return () => clearTimeout(t)
  }, [typed])
  useEffect(() => {
    let live = true
    api
      .get<InstalledAddon[]>('/api/addons')
      .then((r) => live && setInstalled(Array.isArray(r) ? r.filter((x) => x.installed) : []))
      .catch(() => undefined)
    return () => {
      live = false
    }
  }, [tick, ended])
  useEffect(() => {
    if (!family) return
    let live = true
    setHf(null)
    const p = new URLSearchParams({ family })
    if (kindNow !== 'all') p.set('kind', kindNow)
    if (q.trim()) p.set('q', q.trim())
    api
      .get<{ cards: AddonCard[]; hfFailed: boolean } | AddonCard[]>(`/api/addons/hf?${p.toString()}`)
      .then((r) => {
        if (!live) return
        // `{cards, hfFailed}`: when Hugging Face could not be read the verified cards still come. An older core
        // answered the cards alone.
        if (Array.isArray(r)) setHf({ cards: r, failed: false })
        else setHf({ cards: Array.isArray(r?.cards) ? r.cards : [], failed: !!r?.hfFailed })
      })
      .catch((e) => {
        if (!live) return
        // 502: every repository read failed. Anything else is told as it is.
        if (!(e instanceof ApiError) || e.status === 502) setHf({ cards: [], failed: true })
        else {
          setHf({ cards: [], failed: false })
          toast(addonRefusal(e, m))
        }
      })
    return () => {
      live = false
    }
  }, [family, kindNow, q, tick, ended, m])

  const install = (c: AddonCard, file?: string) => {
    const body = c.verified ? { verified: c.id } : { repo: c.repo, ...(file ? { file } : {}) }
    void api
      .post<Job>('/api/addons/install', { ...body, family, actor: HUMAN })
      .then((j) =>
        useStudio.setState((s) => ({
          jobs: s.jobs.some((x) => x.id === j.id) ? s.jobs : [...s.jobs, j],
        })),
      )
      .catch((e) => toast(addonRefusal(e, m)))
  }
  const remove = async (c: InstalledAddon) => {
    if (!(await askConfirm(a.removeAsk(c.hidden ? a.hidden : (c.name ?? c.id)), a.remove, undefined, true))) return
    try {
      await api.delete(`/api/addons/${encodeURIComponent(c.id)}`, {
        actor: HUMAN,
      })
      again()
    } catch (e) {
      toast(addonRefusal(e, m))
    }
  }
  const installing = (c: { id: string }) =>
    [...jobs]
      .reverse()
      .find(
        (j) =>
          j.kind === 'install-addon' &&
          (j.state === 'queued' || j.state === 'running') &&
          (j.label === `Install add-on ${c.id}` || j.label.startsWith(`Install add-on ${c.id}--`)),
      )

  // The system picker where the desktop app has one; a typed path in the browser.
  const startAdd = async () => {
    if (!hasPickers()) return setAdding({})
    try {
      const [file] = await pick({ kind: 'addonFile', lang })
      if (file) setAdding({ picked: file })
    } catch (e) {
      toast(plainError(e, m))
    }
  }

  if (families && families.length === 0)
    return (
      <div className="store-main addon-store scroll-area">
        <EmptyState
          icon="sparkle"
          text={a.noFamily}
          action={
            <button type="button" className="primary" onClick={onModels}>
              {a.openModels}
            </button>
          }
        />
      </div>
    )

  const kindOk = (x: { kind: AddonKind }) => kindNow === 'all' || x.kind === kindNow
  const needle = q.trim().toLowerCase()
  const textOk = (x: { name?: string; id: string }) => !needle || `${x.name ?? ''} ${x.id}`.toLowerCase().includes(needle)
  const mine = installed.filter((x) => x.hidden || (kindOk(x) && textOk(x) && fitsFamily(x, current)))
  const verified = (hf?.cards ?? []).filter((c) => c.verified)
  const others = (hf?.cards ?? []).filter((c) => !c.verified)
  const section = (title: string, n: number, body: ReactNode) =>
    n > 0 && (
      <section className="addon-section">
        <h3>{title}</h3>
        <ul className="store-cards">{body}</ul>
      </section>
    )

  return (
    <div className="store-main addon-store scroll-area">
      <div className="store-tools">
        <label>
          <span>{a.family}</span>
          <select aria-label={a.family} value={family} onChange={(e) => setFamily(e.target.value)}>
            {(families ?? []).map((f) => (
              <option key={f.id} value={f.id}>
                {f.name}
              </option>
            ))}
          </select>
        </label>
        <div role="tablist" aria-label={a.kindFilter} className="addon-kinds">
          {KINDS.filter((k) => k === 'all' || takes(current, k)).map((k) => (
            <button key={k} type="button" role="tab" aria-selected={kindNow === k} onClick={() => setKind(k)}>
              {a.kinds[k]}
            </button>
          ))}
        </div>
        <input type="search" aria-label={a.search} placeholder={a.search} value={typed} onChange={(e) => setTyped(e.target.value)} />
        <button type="button" disabled={!family} onClick={() => void startAdd()}>
          {a.addFile}
        </button>
      </div>
      {section(
        a.installed,
        mine.length,
        mine.map((c) => <Card key={c.id} c={c} installing={installing(c)} onRemove={(x) => void remove(x)} />),
      )}
      {!hf && !!family && <Skeleton kind="tile" count={3} className="store-cards" label={a.loading} />}
      {hf?.failed && (
        <p className="store-error">
          {a.hfFailed}{' '}
          <button type="button" onClick={again}>
            {a.retry}
          </button>
        </p>
      )}
      {section(
        a.verified,
        verified.length,
        verified.map((c) => (
          <Card key={c.id} c={c} installing={installing(c)} onInstall={install} onRemove={c.installed ? (x) => void remove(x) : undefined} />
        )),
      )}
      {section(
        a.hf,
        others.length,
        others.map((c) => <Card key={c.id} c={c} installing={installing(c)} onInstall={install} onRemove={c.installed ? (x) => void remove(x) : undefined} />),
      )}
      {hf && !hf.failed && mine.length === 0 && hf.cards.length === 0 && <p className="muted">{a.nothing}</p>}
      {adding && <AddFile family={family} picked={adding.picked} onDone={again} onClose={() => setAdding(null)} />}
    </div>
  )
}
