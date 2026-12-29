// The model store (spec: Open-VFX-Studio-dev specs/2026-12-07-model-store-design.md). A large dialog like Settings:
// sources and capabilities on the left, search and filters on top, cards that say in one line what a model does, its
// size, whether it runs on this PC (and why not), the licence only where it limits something, and the one action that
// verdict allows. Everything else is under Details. A model whose download runs its own code asks first.
//
// A Hugging Face card (stage 2b, spec "Bringing a Hugging Face model in") is judged again once it scrolls into view:
// OVS reads the repository (no weights) and says how it connects (Runs on this PC, Needs the agent, Can't run here),
// the best version for this PC and the other versions, each with its verdict.
import { useCallback, useEffect, useRef, useState } from 'react'
import { api, ApiError } from '../api'
import { knownCause, plainError, storeRefusal } from '../errors'
import { asksOwnApp, inOwnApp, lacks } from '../agents'
import { downloadText, sizeText, type Download } from '../downloadSize'
import { t as words, useT, type Messages } from '../i18n'
import type { WhyParams } from '../i18n/en'
import { formats } from '../i18n/format'
import { Choice } from '../words/rows'
import { forgetKept, readKept, writeKept } from '../kept'
import { changed, toStorage, useFolderChanges } from '../modelsFolder'
import { originOf, removeAsk } from '../removeAsk'
import { ACCOUNT_EVENT, ACCOUNT_REFUSALS, accountUsable, HUMAN, useStudio, type Job } from '../store'
import { Grow } from '../ui/Grow'
import { useFocusBack } from '../ui/Leave'
import { labelOf, LicenceBadge, type Label } from '../ui/LicenceBadge'
import { Skeleton } from '../ui/Skeleton'
import { modelSummary } from '../cardWords'
import { Refusal } from './AccountSettings'
import { AddonStore, type AddonKind } from './AddonStore'
import { fixModel, testModel } from './FirstTry'
import { EntryDetails, EntryLines, ListDate, ListNote, unproven, untried, type CollectionList, type Entry } from './Collection'
import { openSettings } from './SettingsDialog'
import { EmptyState } from './EmptyState'
import { Ask, Over } from '../ui/Ask'
import { Backdrop } from '../ui/Backdrop'
import { Reason } from '../ui/Reason'
import { askConfirm } from '../ui/ConfirmDialog'

export type Status = 'ready' | 'installable' | 'slow' | 'needsAccount' | 'notEnoughDisk' | 'tooBig' | 'unsupportedHere' | 'unsupportedModel'
type Reasons = {
  gpu: { needGb: number; haveGb: number; name: string; fit: string }
  /** The card would do, but the parts that wait in RAM have no room there. */
  shortOfRam?: { needGb: number; mayGb: number; enoughWithMore: boolean }
  ramGb: number
  disk: { needGb: number; envGb?: number; freeGb: number; enough: boolean }
  platform: string
  platformStatus: string
  runner: string | null
  gated: boolean
  license: string | null
  commercial: boolean | null
  verified: boolean
  remoteCode: boolean
}
export type StoreCard = {
  id: string
  name: string
  summary: string
  /** `summary` in Korean, when the recipe has it. */
  summaryKo?: string
  source: 'verified' | 'huggingface' | 'agent'
  kind: string
  capabilities: string[]
  runner: string | null
  repo: string | null
  /** Of a model with no Hugging Face repository: the page of the GitHub release its files are in. */
  releasePage?: string
  sizeGb: number
  /** Not installed: what an install fetches on this PC. */
  download?: Download
  vramGb: number
  license: string | null
  commercial: boolean | null
  /** What the licence allows, as the core reads it (older cores send none: it is read from `license` and `commercial`). */
  label?: Label
  downloads: number | null
  /** When a Hugging Face model's repository was made (ISO time). */
  createdAt?: string | null
  /** A Hugging Face model's likes. */
  likes?: number | null
  remoteCode: boolean
  verdict: { status: Status; reasons: Reasons }
  /** The error of OVS's one try right after installing an unverified model. */
  smokeError?: string | null
  /** The error of the one small run OVS gave a family it made from a Hugging Face repository (it stays installed). */
  trialError?: string | null
  /** Installed and never seen working on this kind of PC: it can be tested. */
  canTry?: boolean
  /** A model the user's agent made: `working`, or `notWorkingYet` (no version has worked; Remove clears it). */
  agentState?: 'working' | 'notWorkingYet'
  /** The last try's error of the version being made. */
  agentError?: string | null
  /** An agent-made model that loads its decoder in half precision (the core's advice; shown in the studio's words). */
  note?: string | null
  /** An agent-made model written by older model rules: what each newer version of the rules added (the core's lines). */
  rulesBehind?: string[]
  /** What the makers' model can do and its connection does not offer, as the agent that made it said. */
  leavesOut?: string[]
  /** An entry of the public model collection: what is known of it on this kind of PC. */
  collection?: Entry | null
  /** Its files are in the models' folder, but this OVS did not put them there and has not checked them: Install does. */
  unchecked?: boolean
}
/** The orders the store lists Hugging Face's results in (`sort` of `GET /api/models/store`). */
type Sort = 'downloads' | 'trending' | 'newest'
const SORTS: Sort[] = ['downloads', 'trending', 'newest']
/** Whole days from an ISO time to now. */
const daysSince = (iso: string) => Math.max(0, Math.floor((Date.now() - Date.parse(iso)) / 86_400_000))

type StoreReply = { cards: StoreCard[]; hfError?: string; hfMissing?: number; hfMore?: boolean; list?: CollectionList }

/** How a Hugging Face repository connects (`GET /api/models/hf/inspect`, crates/ovs-core/src/models/inspect.rs). */
export type Connect = 'ready' | 'agent' | 'cantRun'
/** One version of the repository's denoiser, judged with the rest of the family; `sizeGb` is all its files, `download` what comes to this PC. */
export type Version = { id: string; label: string; precision: string; sizeGb: number; download?: Download; vramGb: number; verdict: { status: Status; reasons: Reasons } }
export type Inspection = {
  repo: string
  connect: Connect
  /** Why it needs the agent or cannot run here (the core's words, in English). */
  why?: string | null
  /** `why` as a code and its values, said in the user's language (`modelStore.whyCode`). */
  whyCode?: string | null
  whyParams?: WhyParams | null
  task?: 'image' | 'video' | null
  versions: Version[]
  /** The version this PC and the Quality setting take. */
  best?: string | null
  license?: string | null
  commercial?: boolean | null
  label?: Label
  gated: boolean
}
/** A card's inspection: the answer, what Hugging Face refused (gated), or `failed` (no answer, twice). */
type Inspected = { inspection?: Inspection; refused?: Refused; failed?: boolean }

/** Inspections in flight at most: a search shows many cards, and each reads Hugging Face. */
export const INSPECT_AT_ONCE = 4
/** The runner standard diffusers repositories went through before OVS made families of them (none takes it now). */
const OLD_RUNNER = 'diffusers-text-to-image'
/** Cards judged by reading the repository: Hugging Face models no other runner installs, not installed here. */
const inspectable = (c: StoreCard): boolean => c.source === 'huggingface' && !!c.repo && (c.runner == null || c.runner === OLD_RUNNER) && c.verdict.status !== 'ready'
/** The explainer at the top of the Hugging Face section was put away (`dismissed`). */
const EXPLAINER_KEY = 'ovs.hfExplainer'

/** An agent can take a request where the user talks to one: in its own app, one that is connected; in the chat here, an
 *  agent that can start (a key saved when it runs on one, a command for another agent) and does not wait for a sign-in or
 *  stand stopped (it starts with the first message). Until the settings are read, only a connected one counts. */
export function useAgentConnected(): boolean {
  useEffect(() => void useStudio.getState().loadAgentSettings().catch(() => undefined), [])
  return useStudio((s) => {
    const set = s.agentSettings
    if (!set || asksOwnApp(s)) return s.agents.some(inOwnApp)
    return lacks(set) === null && s.chat.status.state !== 'needsSignIn' && s.chat.status.state !== 'error'
  })
}

/** Inspects the repositories of cards in view, at most `INSPECT_AT_ONCE` at a time, each once (the core caches what
 *  Hugging Face said); one that fails is tried once more, then marked `failed`. `seen(repo, false)`: out of view before
 *  its turn, it is not asked. `forget`: ask again (the account changed); answers to questions asked before are dropped.
 *  `retry`: ask a failed one again. */
function useInspector() {
  const [results, setResults] = useState<Record<string, Inspected>>({})
  const [gen, setGen] = useState(0)
  const st = useRef({ queue: [] as string[], busy: new Set<string>(), done: new Set<string>(), tries: new Map<string, number>(), gen: 0, live: true })
  useEffect(() => {
    const s = st.current
    s.live = true
    return () => {
      s.live = false
    }
  }, [])
  const pump = useCallback(() => {
    const s = st.current
    while (s.live && s.busy.size < INSPECT_AT_ONCE && s.queue.length > 0) {
      const repo = s.queue.shift()!
      const asked = s.gen
      s.busy.add(repo)
      void api
        .get<Inspection>(`/api/models/hf/inspect?repo=${encodeURIComponent(repo)}`)
        .then((i): Inspected | 'again' => (i && typeof i.connect === 'string' && Array.isArray(i.versions) ? { inspection: i } : { failed: true }))
        .catch((e): Inspected | 'again' =>
          // Gated: say which step Hugging Face wants (connect, accept the terms), as an install would. Else Hugging
          // Face did not answer: once more, after the others waiting.
          e instanceof ApiError && ACCOUNT_REFUSALS.includes(e.error.code) ? { refused: { code: e.error.code, message: e.error.message, url: e.error.url } } : 'again',
        )
        .then((answer) => {
          // Asked before the account changed: that answer is not this one's.
          if (asked !== s.gen) return
          s.busy.delete(repo)
          if (!s.live) return
          const tries = s.tries.get(repo) ?? 0
          if (answer === 'again') s.tries.set(repo, tries + 1)
          const r = answer === 'again' ? (tries < 1 ? null : { failed: true }) : answer
          if (r) {
            s.done.add(repo)
            setResults((x) => ({ ...x, [repo]: r }))
          } else s.queue.push(repo)
          pump()
        })
    }
  }, [])
  const seen = useCallback(
    (repo: string, visible: boolean) => {
      const s = st.current
      if (!visible) {
        s.queue = s.queue.filter((r) => r !== repo)
        return
      }
      if (s.done.has(repo) || s.busy.has(repo) || s.queue.includes(repo)) return
      s.queue.push(repo)
      pump()
    },
    [pump],
  )
  const forget = useCallback(() => {
    const s = st.current
    s.gen += 1
    s.done.clear()
    s.busy.clear()
    s.tries.clear()
    s.queue = []
    setResults({})
    setGen((g) => g + 1)
  }, [])
  const retry = useCallback(
    (repo: string) => {
      const s = st.current
      s.done.delete(repo)
      s.tries.delete(repo)
      setResults(({ [repo]: _, ...rest }) => rest)
      seen(repo, true)
    },
    [seen],
  )
  const set = useCallback((repo: string, r: Inspected) => setResults((x) => ({ ...x, [repo]: r })), [])
  return { results, gen, seen, forget, retry, set }
}

/** A reason the core sent, in the user's language when it came with a code OVS knows; else its own words. */
/** The kinds of model in `params` by their name here, in quotes; sizes with their unit. */
function whyWords(params: WhyParams, m: Messages): WhyParams {
  const f = formats()
  const kind = (tag: string) => f.quote(Object.hasOwn(m.modelStore.tasks, tag) ? m.modelStore.tasks[tag]! : tag)
  return Object.fromEntries(Object.entries(params).map(([k, v]) => [k, !v ? v : ['makes', 'says', 'tag'].includes(k) ? kind(v) : /Gb$/.test(k) && Number.isFinite(Number(v)) ? f.gb(Number(v), 2) : v]))
}
export function whyText(why: string | null | undefined, code: string | null | undefined, params: WhyParams | null | undefined, m: Messages): string | null {
  const say = code && Object.hasOwn(m.modelStore.whyCode, code) ? m.modelStore.whyCode[code as keyof Messages['modelStore']['whyCode']] : null
  if (code === 'noRam') return m.modelStore.because.noRam(Number(params?.needGb), Number(params?.mayGb), !!params?.more)
  return say ? say(whyWords(params ?? {}, m)) : (why ?? null)
}

/** At the top of the Hugging Face section: what the labels mean, and whether an agent is connected. Put away with Got it (kept); How does this work? brings it back. */
function HfExplainer({ connected, onConnect }: { connected: boolean; onConnect: () => void }) {
  const m = useT()
  const e = m.modelStore.explainer
  const [shown, setShown] = useState(() => readKept(EXPLAINER_KEY) !== 'dismissed')
  if (!shown)
    return (
      <p className="store-how">
        <button
          type="button"
          className="link"
          onClick={() => {
            forgetKept(EXPLAINER_KEY)
            setShown(true)
          }}
        >
          {e.howItWorks}
        </button>
      </p>
    )
  const label = (k: 'ready' | 'agent') => (
    <li>
      <strong className={`store-label is-${k}`}>{m.modelStore.connect[k]}</strong> {e[k]}
    </li>
  )
  return (
    <section className="store-explainer" aria-labelledby="store-explainer-title">
      <h3 id="store-explainer-title">{e.title}</h3>
      <ul className="store-explainer-labels">
        {label('ready')}
        {label('agent')}
      </ul>
      <div className="store-explainer-foot">
        <span className={`store-agent-state${connected ? ' is-on' : ''}`}>{connected ? e.connected : e.notConnected}</span>
        {!connected && (
          <button type="button" className="primary" onClick={onConnect}>
            {m.modelStore.connectAgent}
          </button>
        )}
        <span className="spacer" />
        <button
          type="button"
          onClick={() => {
            writeKept(EXPLAINER_KEY, 'dismissed')
            setShown(false)
          }}
        >
          {e.dismiss}
        </button>
      </div>
    </section>
  )
}

/** Opens the store from anywhere (File menu, Generate tab). */
export const SHOW_MODEL_STORE = 'ovs:show-model-store'
export const openModelStore = () => window.dispatchEvent(new Event(SHOW_MODEL_STORE))
/** Where the store opens: the Add-ons section on one family, kind and search (a guide's "Install …"). */
/** Where the library opens: the add-ons on a family, kind and search; or the models on a search (a recipe card's
 *  model, to install the version it was made with). */
export type StoreStart = { view: 'addons' | 'models'; family?: string; kind?: AddonKind; q?: string }
export const openAddonStore = (start: StoreStart) => window.dispatchEvent(new CustomEvent<StoreStart>(SHOW_MODEL_STORE, { detail: start }))

type Section = { id: string; source?: string; capability?: string }
const SOURCES: Section[] = [{ id: 'all' }, { id: 'installed', source: 'installed' }, { id: 'hf', source: 'hf' }]
/** What models do, grouped as the store's design has them (spec: model store › Studio). One row a job: the core lists
 * under it what Hugging Face calls by another name. */
const GROUPS = [
  { id: 'generate', caps: ['text-to-image', 'text-to-video', 'text-to-audio'] },
  { id: 'vfx', caps: ['segment', 'matte', 'remove-object', 'depth', 'track-points'] },
  { id: 'quality', caps: ['upscale', 'frames-between'] },
  { id: 'audio', caps: ['speech-to-text', 'text-to-speech', 'music', 'clean-sound'] },
] as const

const toast = (e: unknown) => useStudio.getState().showToast(plainError(e, words()))

/** Why the verdict is what it is: on the card when it cannot be installed, else under Details. */
export function mainReason(c: StoreCard, m: Messages): string {
  const r = c.verdict.reasons
  const b = m.modelStore.because
  switch (c.verdict.status) {
    case 'ready':
      return b.ready
    case 'installable':
      return b.fits(r.gpu.needGb, r.gpu.haveGb)
    case 'slow':
      if (r.gpu.fit === 'cpu') return r.platformStatus === 'untested' ? b.cpuUntested : b.cpu
      return r.gpu.fit === 'tight' ? b.slow(r.gpu.needGb, r.gpu.haveGb) : b.slower
    case 'needsAccount':
      return b.gated
    case 'notEnoughDisk':
      return b.disk(sizeText(r.disk.needGb), sizeText(r.disk.freeGb), r.disk.envGb ? sizeText(r.disk.envGb) : undefined)
    case 'tooBig':
      if (r.shortOfRam) return b.noRam(r.shortOfRam.needGb, r.shortOfRam.mayGb, r.shortOfRam.enoughWithMore)
      return b.tooBig(r.gpu.needGb, r.gpu.haveGb)
    case 'unsupportedHere':
      if (r.gpu.fit === 'none') return b.noGpu
      return b.platform(r.platform)
    case 'unsupportedModel':
      return b.noRunner
  }
}

/** A summary's first sentence: what the card says. The whole is under Details. */
const firstSentence = (s: string) => s.split(/(?<=\.)\s/)[0]!

function reasonLines(c: StoreCard, m: Messages): string[] {
  const r = c.verdict.reasons
  const x = m.modelStore.reason
  return [
    x.gpu(r.gpu.name, r.gpu.haveGb, r.gpu.needGb),
    x.ram(r.ramGb),
    // An installed model fetches nothing more.
    ...(c.verdict.status === 'ready' ? [] : [x.disk(downloadText(c), sizeText(r.disk.freeGb), c.download?.packagesGb ? sizeText(c.download.packagesGb) : undefined)]),
    x.platform(r.platform, r.platformStatus),
    ...(r.runner ? [x.runner(r.runner)] : []),
    x.license(r.license ?? '', r.commercial),
    r.verified ? x.verified : x.notVerified,
    ...(r.remoteCode ? [x.code] : []),
    ...(r.gated ? [x.gated] : []),
  ]
}

/** A job installing card `c`: "Install <name> (…)", or "Install <name> <version> (…)" for a family OVS makes. */
const installsCard = (j: Job, c: StoreCard) =>
  j.kind === 'install-model' && (j.label.startsWith(`Install ${c.name} (`) || (j.subject === c.name && j.label.startsWith(`Install ${c.name} `)))
const installJob = (jobs: Job[], c: StoreCard) => [...jobs].reverse().find((j) => installsCard(j, c) && (j.state === 'queued' || j.state === 'running'))

/** What Hugging Face refused: the answer of an install request, or of the last failed install job. */
type Refused = { code: string; message: string; url?: string }
const refusedJob = (jobs: Job[], c: StoreCard, hidden: string[]): Refused | undefined => {
  const j = [...jobs].reverse().find((x) => installsCard(x, c))
  return j?.state === 'failed' && j.errorCode && !hidden.includes(j.id) ? { code: j.errorCode, message: j.error ?? '', url: j.errorUrl } : undefined
}

type CardProps = {
  c: StoreCard
  refused?: Refused
  hidden: string[]
  /** The inspection of its repository: undefined while not asked or waiting. */
  inspected?: Inspected
  /** Reports the card in or out of view (only inspectable cards). */
  seen: (repo: string, visible: boolean) => void
  /** Changes when inspections start over (the account changed). */
  gen: number
  /** Asks a failed inspection again. */
  retry: (repo: string) => void
  connected: boolean
  onInstall: (c: StoreCard, version?: string) => void
  onRemove: (c: StoreCard) => void
  /** Takes the newer version of an entry of the collection. */
  onUpdate: (c: StoreCard) => void
  onAskAgent: (c: StoreCard) => void
  onFix: (c: StoreCard) => void
  /** Asks the agent to update an agent-made model written by older model rules. */
  onUpdateRules: (c: StoreCard) => void
  onAddMissing: (c: StoreCard) => void
}

/** Why a model did not run here: the cause where it is known, and what the program said behind Details. */
function TryError({ text, say }: { text: string; say: (why: string | null) => string }) {
  return (
    <p className="store-error">
      <Reason said={say(knownCause(text, useT()))} technical={text} />
    </p>
  )
}

function Card({ c, refused, hidden, inspected, seen, gen, retry, connected, onInstall, onRemove, onUpdate, onAskAgent, onFix, onUpdateRules, onAddMissing }: CardProps) {
  const m = useT()
  const lang = useStudio((s) => s.lang)
  const summary = modelSummary(c, lang)
  const firstTry = (why: string | null) => formats().sentences([m.modelStore.firstTryFailed, why])
  const [details, setDetails] = useState(false)
  const jobs = useStudio((s) => s.jobs)
  const job = installJob(jobs, c)
  const testing = jobs.some((j) => j.kind === 'try-model' && j.subject === c.name && (j.state === 'queued' || j.state === 'running'))
  const el = useRef<HTMLLIElement>(null)
  const repo = inspectable(c) ? c.repo : null
  // Judged from the repository once it comes into view (or at once where nothing tells what is in view).
  useEffect(() => {
    if (!repo) return
    const node = el.current
    if (typeof IntersectionObserver === 'undefined' || !node) {
      seen(repo, true)
      return () => seen(repo, false)
    }
    const io = new IntersectionObserver((es) => es.forEach((e) => seen(repo, e.isIntersecting)), { rootMargin: '200px' })
    io.observe(node)
    return () => {
      io.disconnect()
      seen(repo, false)
    }
  }, [repo, gen, seen])
  const i = repo ? inspected?.inspection : undefined
  const best = i?.versions.find((v) => v.id === i.best)
  // The verdict shown: the best version's once inspected, else the quick one from the search.
  const verdict = best?.verdict ?? c.verdict
  const shown: StoreCard = { ...c, verdict, ...(best && { sizeGb: best.sizeGb, download: best.download }) }
  const refusal = refused ?? (repo ? inspected?.refused : undefined) ?? refusedJob(jobs, c, hidden)
  const st = verdict.status
  const canInstall = st === 'installable' || st === 'slow'
  const unfinished = c.agentState === 'notWorkingYet'
  // Waiting for the inspection of a repository the quick look could not place: no "Not supported yet" meanwhile, and
  // none for an image or video model whose inspection failed either (it says so, and offers to check again).
  const waiting = !!repo && !inspected && st === 'unsupportedModel'
  const whyClass = `store-because store-why${i?.whyCode && Object.hasOwn(m.modelStore.whyCode, i.whyCode) ? '' : ' is-raw'}`
  const media = /image|video/.test(c.kind) || c.capabilities.some((x) => /image|video/.test(x)) || c.runner === OLD_RUNNER
  const unchecked = !!repo && !!inspected?.failed && st === 'unsupportedModel' && media
  const why = i ? whyText(i.why, i.whyCode, i.whyParams, m) : null
  const label = i?.license !== undefined ? labelOf(i.license, i.commercial, i.label) : labelOf(c.license, c.commercial, c.label)
  const size = (best || !i) && shown.sizeGb > 0 && <span className="store-size">{st === 'ready' ? sizeText(shown.sizeGb) : downloadText(shown)}</span>
  const blocked = !canInstall && st !== 'ready'
  const installable = (v: Version) => v.verdict.status === 'installable' || v.verdict.status === 'slow'
  return (
    <li ref={el} data-testid="store-card" className={`store-card is-${i ? `connect-${i.connect}` : st}`}>
      <div className="store-card-head">
        <span className="store-card-name">{c.name}</span>
        {c.source === 'verified' && !unproven(c.collection) && <span className="store-badge verified">{m.modelStore.verifiedBadge}</span>}
        {c.source === 'agent' && <span className="store-badge agent">{m.modelStore.madeByAgent}</span>}
      </div>
      {/* A repository says who made it, which is all a Hugging Face model tells about itself. */}
      {c.source === 'huggingface' && c.repo ? <p className="store-card-repo">{c.repo}</p> : summary && <p className="store-card-summary">{firstSentence(summary)}</p>}
      {i ? (
        <>
          <p className={`store-status is-connect-${i.connect}`}>
            <strong>{m.modelStore.connect[i.connect]}</strong>
            {size}
          </p>
          {i.connect === 'cantRun' && why && <p className={whyClass}>{why}</p>}
        </>
      ) : unchecked ? (
        <p className="store-status is-waiting">{m.modelStore.inspectFailed}</p>
      ) : waiting ? (
        <p className="store-status is-waiting sweep" role="status">
          {m.modelStore.inspecting}
        </p>
      ) : (
        <>
          <p className={`store-status is-${unfinished ? 'unsupportedModel' : st}`}>
            <strong>{unfinished ? m.modelStore.notWorkingYet : m.modelStore.status[st]}</strong>
            {size}
          </p>
          {!unfinished && blocked && !c.collection?.build?.why && <p className="store-because">{mainReason(c, m)}</p>}
        </>
      )}
      {c.unchecked && !job && !c.collection?.withdrawn && <p className="store-because">{m.storage.notCheckedHint}</p>}
      {c.collection && <EntryLines entry={c.collection} installed={st === 'ready'} />}
      {st === 'needsAccount' && (!i || i.connect === 'ready') && !refusal && !job && (
        <p className="store-refusal">
          <button type="button" onClick={() => openSettings('accounts')}>
            {m.accounts.openAccounts}
          </button>
        </p>
      )}
      {st === 'notEnoughDisk' && !job && (
        <p className="store-refusal">
          <button
            type="button"
            onClick={() => {
              toStorage.wanted = true
              openSettings('models')
            }}
          >
            {m.storage.moveModels}
          </button>
        </p>
      )}
      {c.agentError && <TryError text={c.agentError} say={(why) => m.modelStore.lastTry(why ?? m.jobs.failed)} />}
      <LicenceBadge label={label} />
      {c.smokeError && <TryError text={c.smokeError} say={firstTry} />}
      {c.trialError && <TryError text={c.trialError} say={firstTry} />}
      {c.note && <p className="store-error">{m.modelStore.decoderHalf}</p>}
      {!!c.rulesBehind?.length && (
        <div className="store-rules">
          <p className="store-error">{m.modelStore.olderRules}</p>
          <ul className="store-rules-lines">
            {c.rulesBehind.map((line) => (
              <li key={line}>{line}</li>
            ))}
          </ul>
          <button type="button" onClick={() => onUpdateRules(c)}>
            {connected ? m.modelStore.updateWithAgent : m.modelStore.connectAgent}
          </button>
        </div>
      )}
      {!!c.leavesOut?.length && (
        <div className="store-rules">
          <p className="store-left-out">{m.modelStore.leavesOut}</p>
          <ul className="store-rules-lines">
            {c.leavesOut.map((line) => (
              <li key={line}>{line}</li>
            ))}
          </ul>
          <button type="button" onClick={() => onAddMissing(c)}>
            {connected ? m.modelStore.askAgentButton : m.modelStore.connectAgent}
          </button>
        </div>
      )}
      {refusal && !job && (
        <p className="store-error store-refusal">
          <Refusal code={refusal.code} message={refusal.message} url={refusal.url} name={c.name} />
        </p>
      )}
      <Grow open={details}>
        <div className="store-details">
          {summary && firstSentence(summary) !== summary && <p>{summary}</p>}
          {c.collection && <EntryDetails entry={c.collection} installed={c.verdict.status === 'ready'} onInstall={job ? undefined : (v) => onInstall(c, v)} />}
          {i?.connect === 'agent' && why && <p className={whyClass}>{why}</p>}
          {!!i?.versions.length && (
            <ul data-testid="store-versions" className="store-versions">
              {i.versions.map((v) => (
                <li key={v.id} className={v.id === i.best ? 'is-best' : undefined}>
                  <span className="store-version-name">{v.label}</span>
                  <span className="store-version-size">{downloadText(v)}</span>
                  <span className={`store-version-status is-${v.verdict.status}`}>{m.modelStore.status[v.verdict.status]}</span>
                  {installable(v) && v.id !== i.best && !job && (
                    <button type="button" className="link" onClick={() => onInstall(c, v.id)}>
                      {m.modelStore.install}
                    </button>
                  )}
                </li>
              ))}
            </ul>
          )}
          {(!i || i.connect === 'ready') && (
            <ul className="store-reasons">
              {(st === 'slow' && !untried(c.collection) ? [mainReason(shown, m)] : []).concat(reasonLines(shown, m).filter((l) => l !== m.modelStore.reason.verified || !unproven(c.collection))).map((l) => (
                <li key={l}>{l}</li>
              ))}
            </ul>
          )}
          {(c.repo || c.releasePage) && (
            <p className="store-meta">
              {c.createdAt && <span>{m.modelStore.published(daysSince(c.createdAt))}</span>}
              {c.downloads != null && <span>{m.modelStore.downloads(c.downloads)}</span>}
              {c.likes != null && <span>{m.modelStore.likes(c.likes)}</span>}
              <a href={c.repo ? `https://huggingface.co/${c.repo}` : c.releasePage} target="_blank" rel="noopener noreferrer">
                {m.modelStore.page}
              </a>
            </p>
          )}
        </div>
      </Grow>
      <div className="store-actions">
        <button type="button" className="link" aria-expanded={details} onClick={() => setDetails(!details)}>
          {m.modelStore.details}
        </button>
        <span className="spacer" />
        {job ? (
          <span className="store-installing">{m.modelStore.installing(Math.round(job.progress * 100))}</span>
        ) : i?.connect === 'agent' ? (
          <button type="button" onClick={() => onAskAgent(c)}>
            {connected ? m.modelStore.askAgentButton : m.modelStore.connectAgent}
          </button>
        ) : unchecked && repo ? (
          <button type="button" onClick={() => retry(repo)}>
            {m.modelStore.checkAgain}
          </button>
        ) : i?.connect === 'cantRun' ? null : i && best ? (
          <button type="button" disabled={!canInstall} title={canInstall ? undefined : mainReason(shown, m)} onClick={() => onInstall(c, best.id)}>
            {m.modelStore.install}
          </button>
        ) : waiting ? null : st === 'ready' || unfinished ? (
          <>
            {c.collection?.newer && (
              <button type="button" onClick={() => onUpdate(c)}>
                {m.collection.update}
              </button>
            )}
            {c.trialError && (
              <button type="button" onClick={() => onFix(c)}>
                {m.collection.fix}
              </button>
            )}
            {c.canTry && (
              <button type="button" disabled={testing} onClick={() => void testModel(c.id, m)}>
                {m.collection.test}
              </button>
            )}
            <button type="button" onClick={() => onRemove(c)}>
              {m.modelStore.remove}
            </button>
          </>
        ) : (
          <button type="button" disabled={!canInstall} title={canInstall ? undefined : mainReason(c, m)} onClick={() => onInstall(c)}>
            {m.modelStore.install}
          </button>
        )}
      </div>
    </li>
  )
}

/** The end of the list while Hugging Face has more: scrolled into view it asks for the next page; a button too. */
/** How many cards the list draws at first, and adds at its end. */
const DRAWN = 48

function LoadMore({ busy, label, onLoad }: { busy: boolean; label: string; onLoad: () => void }) {
  const ref = useRef<HTMLButtonElement>(null)
  const load = useRef(onLoad)
  load.current = onLoad
  useEffect(() => {
    const el = ref.current
    if (!el || typeof IntersectionObserver === 'undefined') return
    const io = new IntersectionObserver((seen) => seen.some((e) => e.isIntersecting) && load.current(), { rootMargin: '200px' })
    io.observe(el)
    return () => io.disconnect()
  }, [])
  return (
    <button ref={ref} type="button" className="store-more" disabled={busy} onClick={onLoad}>
      {label}
    </button>
  )
}

export function ModelStore({ onClose, start }: { onClose: () => void; start?: StoreStart }) {
  const m = useT()
  const [view, setView] = useState<'models' | 'addons'>(start?.view ?? 'models')
  const [section, setSection] = useState<Section>(SOURCES[0]!)
  const [q, setQ] = useState(start?.view === 'models' ? (start.q ?? '') : '')
  const [typed, setTyped] = useState(start?.view === 'models' ? (start.q ?? '') : '')
  const [runsHere, setRunsHere] = useState(false)
  const [commercial, setCommercial] = useState(false)
  const [verifiedOnly, setVerifiedOnly] = useState(false)
  // Stays on from one section to the next; Hugging Face's own list has nothing verified.
  const onlyVerified = verifiedOnly && section.source !== 'hf'
  // The order of Hugging Face's results (the core asks Hugging Face in that order; installed and verified come first).
  const [sort, setSort] = useState<Sort>('downloads')
  const [data, setData] = useState<StoreReply | null>(null)
  // False from a request's start until its first answer: the cards on screen are the last answer's (dimmed).
  const [fresh, setFresh] = useState(true)
  const [confirm, setConfirm] = useState<StoreCard | null>(null)
  // The version of its weights the question is about, when it is not the one this PC takes.
  const [tick, setTick] = useState(0)
  const [refused, setRefused] = useState<Record<string, Refused>>({})
  // Failed jobs refused for want of the account, hidden once it is connected (the store keeps the list).
  const hidden = useStudio((s) => s.hiddenRefusals)
  const inspector = useInspector()
  const { forget } = inspector
  const connected = useAgentConnected()
  // The account changed (connected, disconnected, a token saved, a check): the cards are judged again (a gated one
  // needs the account), and once connected what was refused for want of it is not true any more.
  useEffect(() => {
    const on = (ev: Event) => {
      setTick((n) => n + 1)
      // A gated repository reads differently with the account: inspect again.
      forget()
      if (accountUsable((ev as CustomEvent<{ account?: { connected?: boolean; invalid?: boolean; expired?: boolean } }>).detail?.account)) setRefused({})
    }
    window.addEventListener(ACCOUNT_EVENT, on)
    return () => window.removeEventListener(ACCOUNT_EVENT, on)
  }, [forget])
  const [searching, setSearching] = useState(false)
  // Hugging Face's later pages (page 1, 2, ...), asked for at the end of the list.
  const [page, setPage] = useState(0)
  const [loadingMore, setLoadingMore] = useState(false)
  // The collection may have thousands: drawn a part at a time.
  const [drawn, setDrawn] = useState(DRAWN)
  const lastQs = useRef('')
  const ended = useStudio((s) => s.jobs.filter((j) => (j.kind === 'install-model' || j.kind === 'try-model') && (j.state === 'done' || j.state === 'failed')).length) + useFolderChanges()
  const ref = useRef<HTMLDivElement>(null)
  // Another section is another list: its skeleton shows, not the last section's cards.
  const shownSection = useRef(section.id)
  if (shownSection.current !== section.id) {
    shownSection.current = section.id
    if (data) setData(null)
  }

  useFocusBack(ref)
  // Searching Hugging Face waits for a pause in typing.
  useEffect(() => {
    const t = setTimeout(() => setQ(typed), 300)
    return () => clearTimeout(t)
  }, [typed])
  useEffect(() => {
    let live = true
    const p = new URLSearchParams()
    if (section.source) p.set('source', section.source)
    if (section.capability) p.set('capability', section.capability)
    if (q.trim()) p.set('q', q.trim())
    if (runsHere) p.set('runsHere', '1')
    if (commercial) p.set('commercial', '1')
    if (onlyVerified) p.set('verifiedOnly', '1')
    if (sort !== 'downloads') p.set('sort', sort)
    const qs = p.toString()
    lastQs.current = qs
    setPage(0)
    setDrawn(DRAWN)
    setLoadingMore(false)
    // Hugging Face can take a while: what is installed and verified shows at once, the search results join it.
    const hf = !onlyVerified && !!(q.trim() || section.capability) && section.source !== 'installed'
    let full = false
    setSearching(hf)
    setFresh(false)
    if (hf && !section.source) {
      api
        .get<StoreReply>(`/api/models/store?${qs}&noHf=1`)
        .then((r) => {
          if (!live || full) return
          setData(r)
          setFresh(true)
        })
        .catch(() => undefined)
    }
    api
      .get<StoreReply>(`/api/models/store${qs ? `?${qs}` : ''}`)
      .then((r) => {
        full = true
        if (live) {
          setData(r)
          setSearching(false)
          setFresh(true)
        }
      })
      .catch((e) => {
        full = true
        if (live) {
          setData({ cards: [] })
          setSearching(false)
          setFresh(true)
        }
        toast(e)
      })
    return () => {
      live = false
    }
  }, [section, q, runsHere, commercial, onlyVerified, sort, ended, tick])

  // The next page of Hugging Face's models joins the end of the list (the same section and search).
  const loadMore = () => {
    if (loadingMore || !data?.hfMore) return
    const qs = lastQs.current
    const next = page + 1
    setLoadingMore(true)
    api
      .get<StoreReply>(`/api/models/store?${qs ? `${qs}&` : ''}page=${next}`)
      .then((r) => {
        if (lastQs.current !== qs) return
        setPage(next)
        setData((d) => (d ? { ...d, cards: [...d.cards, ...r.cards.filter((c) => !d.cards.some((x) => x.id === c.id))], hfMore: r.hfMore } : d))
      })
      .catch(toast)
      .finally(() => setLoadingMore(false))
  }

  // The collection's new list was not here yet when the library opened: looked at again until it is.
  const listComing = data?.list?.coming
  useEffect(() => {
    if (!listComing) return
    const again = setTimeout(() => setTick((n) => n + 1), 2000)
    return () => clearTimeout(again)
  }, [listComing, data])

  /** `collection`: what the person said of an entry of the collection (another version of it, take its update). */
  const startInstall = (c: StoreCard, allowCode: boolean, version?: string, collection: { update?: true; version?: string } = version ? { version } : {}) => {
    const req =
      c.source === 'huggingface' && c.repo
        ? api.post<Job>('/api/models/hf/install', { repo: c.repo, ...(version ? { version } : {}), ...(allowCode ? { allowCode: true } : {}), actor: HUMAN })
        : api.post<Job>(`/api/models/${encodeURIComponent(c.id)}/install`, collection)
    setRefused(({ [c.id]: _, ...rest }) => rest)
    void req
      .then((j) => useStudio.setState((s) => ({ jobs: s.jobs.some((x) => x.id === j.id) ? s.jobs : [...s.jobs, j] })))
      .catch((e) => {
        // Hugging Face wants an account, a token that reads gated models, or the terms accepted: say which step, on
        // the card.
        if (e instanceof ApiError && ACCOUNT_REFUSALS.includes(e.error.code)) setRefused((r) => ({ ...r, [c.id]: { code: e.error.code, message: e.error.message, url: e.error.url } }))
        // OVS cannot wire it by itself: the card takes the agent's path.
        else if (e instanceof ApiError && e.error.code === 'NeedsAgent' && c.repo)
          inspector.set(c.repo, {
            inspection: {
              repo: c.repo,
              connect: 'agent',
              why: e.error.message,
              whyCode: (e.error as { whyCode?: string }).whyCode,
              whyParams: (e.error as { whyParams?: WhyParams }).whyParams,
              versions: [],
              license: c.license,
              commercial: c.commercial,
              gated: false,
            },
          })
        else if (e instanceof ApiError && (e.error.code === 'RenewFailed' || e.error.code === 'Keychain'))
          useStudio.getState().showToast(e.error.code === 'RenewFailed' ? m.accounts.refusal.renewFailed : m.accounts.refusal.keychain)
        else refusedToast(e, !!version)
      })
  }
  const refusedToast = (e: unknown, versionAsked = false) => {
    const said = storeRefusal(e, m, versionAsked)
    if (said) useStudio.getState().showToast(said)
    else toast(e)
  }
  // Fetches the signed verified list now (instead of waiting for the daily check).
  const refreshList = () =>
    api
      .post<{ count: number }>('/api/models/registry/refresh', {})
      .then((r) => {
        useStudio.getState().showToast(m.modelStore.refreshed(r.count))
      })
      .catch((e: unknown) => useStudio.getState().showToast(storeRefusal(e, m) ?? plainError(e, m)))
      // Also after a refusal: that may have told OVS that it is too old for the new list.
      .finally(() => setTick((n) => n + 1))
  const install = (c: StoreCard, version?: string) => {
    if (c.remoteCode && c.source === 'huggingface' && !version) setConfirm(c)
    else startInstall(c, false, version)
  }
  // The agent window opens over the studio, not over this dialog: the library closes.
  const askAgent = (c: StoreCard) => {
    useStudio.getState().askAgent(m.modelStore.askAgentText(c.repo ?? c.name))
    onClose()
  }
  const fix = (c: StoreCard) => {
    fixModel(c.name, c.trialError ?? '', m)
    onClose()
  }
  // A model written by older model rules: the agent updates its family for the newer rules.
  const updateRules = (c: StoreCard) => {
    useStudio.getState().askAgent(m.modelStore.updateRulesText(c.name))
    onClose()
  }
  // Its connection leaves something out: the agent adds it.
  const addMissing = (c: StoreCard) => {
    useStudio.getState().askAgent(m.modelStore.addMissingText(c.name))
    onClose()
  }
  // An empty section: the agent is asked to find a model that does it and make it work here.
  const askAgentFor = (what: string) => {
    useStudio.getState().askAgent(m.modelStore.askAgentFor(what))
    onClose()
  }
  const connectAgent = () => {
    useStudio.getState().setAgentOpen(true)
    onClose()
  }
  const remove = async (c: StoreCard) => {
    if (!(await askConfirm(removeAsk(m, c.name, originOf(c)), m.modelStore.remove, undefined, true))) return
    await api
      .delete(`/api/models/${encodeURIComponent(c.id)}`)
      .then(changed)
      .catch((e) => refusedToast(e))
  }

  const tab = (s: Section, label: string) => (
    <button key={s.id} type="button" role="tab" aria-selected={section.id === s.id} onClick={() => setSection(s)}>
      {label}
    </button>
  )
  const showHint = section.source === 'hf' && !q.trim()
  // The first list is on its way: nothing here yet says nothing about what there is.
  const loading = data === null || (!!listComing && data.cards.length === 0 && section.source !== 'hf' && !searching)

  return (
    <Backdrop onClose={onClose}>
      <div
        ref={ref}
        role="dialog"
        aria-modal="true"
        aria-labelledby="store-title"
        tabIndex={-1}
        className="dialog store"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key !== 'Escape') return
          e.stopPropagation()
          onClose()
        }}
      >
        {/* The title and the Models / Add-ons switch share the header row. */}
        <div className="store-head">
          <h2 id="store-title">{m.modelStore.title}</h2>
          <div role="tablist" aria-label={m.addons.switch} className="store-switch">
            {(['models', 'addons'] as const).map((v) => (
              <button key={v} type="button" role="tab" aria-selected={view === v} onClick={() => setView(v)}>
                {m.addons[v]}
              </button>
            ))}
          </div>
        </div>
        {view === 'addons' ? (
          <div className="store-body store-body-single swap-in">
            <AddonStore onModels={() => setView('models')} start={start?.view === 'addons' ? start : undefined} />
          </div>
        ) : (
          <div className="store-body swap-in">
            <div role="tablist" aria-orientation="vertical" aria-label={m.modelStore.sections} className="settings-nav store-nav">
              {SOURCES.map((s) => tab(s, s.id === 'all' ? m.modelStore.all : m.modelStore[s.id as 'installed' | 'hf']))}
              <p className="store-nav-heading">{m.modelStore.byTask}</p>
              {GROUPS.map((g) => (
                <div key={g.id} className="store-nav-group">
                  <p className="store-nav-group-heading">{m.modelStore.groups[g.id]}</p>
                  {g.caps.map((cap) => tab({ id: `cap:${cap}`, capability: cap }, m.collection.cap[cap] ?? m.modelStore.cap[cap as keyof typeof m.modelStore.cap]))}
                </div>
              ))}
              {data?.list && (
                <button type="button" className="link store-refresh" title={m.modelStore.refreshHint} onClick={() => void refreshList()}>
                  {m.modelStore.refresh}
                </button>
              )}
              <ListDate list={data?.list} />
            </div>
            <div className="store-main scroll-area">
              <div className="store-tools">
                <input type="search" aria-label={m.modelStore.search} placeholder={m.modelStore.search} value={typed} onChange={(e) => setTyped(e.target.value)} />
                {section.source !== 'hf' && (
                  <label>
                    <input type="checkbox" checked={verifiedOnly} onChange={(e) => setVerifiedOnly(e.target.checked)} />
                    {m.modelStore.verified}
                  </label>
                )}
                <label>
                  <input type="checkbox" checked={runsHere} onChange={(e) => setRunsHere(e.target.checked)} />
                  {m.modelStore.runsHere}
                </label>
                <label>
                  <input type="checkbox" checked={commercial} onChange={(e) => setCommercial(e.target.checked)} />
                  {m.modelStore.commercial}
                </label>
                <Choice<Sort> label={m.modelStore.sort} value={sort} options={SORTS.map((id) => ({ id, name: m.modelStore.sortBy[id] }))} held={false} onChange={setSort} />
              </div>
              {section.source !== 'hf' && <ListNote list={data?.list} />}
              {section.source === 'hf' && <HfExplainer connected={connected} onConnect={connectAgent} />}
              {data?.hfError && <p className="store-error">{m.modelStore.hfError}</p>}
              {!!data?.hfMissing && <p className="store-error">{m.modelStore.hfMissing(data.hfMissing)}</p>}
              {showHint && <p className="muted">{m.modelStore.hfHint}</p>}
              {data && !loading && data.cards.length === 0 && !showHint && !searching && (
                // Nothing does this yet: the user's agent can make a model work (write_model). The shared empty state,
                // with the way to the agent (DESIGN.md §8).
                <EmptyState
                  icon="sparkle"
                  text={onlyVerified ? m.modelStore.noneVerified : section.capability ? m.modelStore.askAgent : m.modelStore.empty}
                  action={
                    onlyVerified ? (
                      <button type="button" onClick={() => setVerifiedOnly(false)}>
                        {m.media.showAll}
                      </button>
                    ) : section.capability ? (
                      <button type="button" className="primary" onClick={connected ? () => askAgentFor(m.collection.ask[section.capability!] ?? (m.modelStore.capAsk as Record<string, string>)[section.capability!] ?? section.capability!) : connectAgent}>
                        {connected ? m.modelStore.askAgentButton : m.modelStore.connectAgent}
                      </button>
                    ) : undefined
                  }
                />
              )}
              {loading && <Skeleton kind="tile" count={6} className="store-cards" label={searching ? m.modelStore.searching : m.loading.library} />}
              <ul key={section.id} className={fresh ? 'store-cards swap-in' : 'store-cards swap-in is-stale'} aria-busy={!fresh || undefined}>
                {(data?.cards ?? []).slice(0, drawn).map((c) => (
                  <Card
                    key={c.id}
                    c={c}
                    refused={refused[c.id]}
                    hidden={hidden}
                    inspected={c.repo ? inspector.results[c.repo] : undefined}
                    seen={inspector.seen}
                    gen={inspector.gen}
                    retry={inspector.retry}
                    connected={connected}
                    onInstall={install}
                    onRemove={remove}
                    onUpdate={(x) => startInstall(x, false, undefined, { update: true })}
                    onAskAgent={askAgent}
                    onFix={fix}
                    onUpdateRules={updateRules}
                    onAddMissing={addMissing}
                  />
                ))}
              </ul>
              {fresh && data && data.cards.length > drawn ? (
                <LoadMore key={`drawn-${drawn}`} busy={false} label={m.notices.more} onLoad={() => setDrawn((n) => n + DRAWN)} />
              ) : (
                data?.hfMore && fresh && <LoadMore key={page} busy={loadingMore} label={loadingMore ? m.modelStore.loadingMore : m.modelStore.more} onLoad={loadMore} />
              )}
              {/* Hugging Face's results join the list: their cards' shapes wait after what is here. */}
              {searching && data !== null && <Skeleton kind="tile" count={3} className="store-cards" label={m.modelStore.searching} />}
            </div>
          </div>
        )}
        <div className="settings-foot">
          <button type="button" onClick={onClose}>
            {m.modelStore.close}
          </button>
        </div>
        <Over>
          {confirm && (
            <Ask title={m.modelStore.confirmTitle} onClose={() => setConfirm(null)}>
              <p>{m.modelStore.confirmBody(confirm.repo ?? confirm.name)}</p>
              <div className="confirm-actions">
                <button type="button" onClick={() => setConfirm(null)}>
                  {m.modelStore.cancel}
                </button>
                <button
                  type="button"
                  className="primary"
                  onClick={() => {
                    startInstall(confirm, true)
                    setConfirm(null)
                  }}
                >
                  {m.modelStore.installAnyway}
                </button>
              </div>
            </Ask>
          )}
        </Over>
      </div>
    </Backdrop>
  )
}
