// Studio state: confirmed server state + a queue of our own in-flight batches (R29).
//
//  - `confirmed` is server truth: advanced only by WS `ops` events (and by a full re-sync).
//  - `pending` are our own batches whose edit the server has not confirmed yet, in send order. Each carries
//    a `clientBatchId` that the server echoes in the WS event and the HTTP response.
//  - The state the UI shows = pending re-applied (applyOps, empty locks) on top of confirmed.
//  - Foreign event: applied to confirmed, pending re-applied (a batch that no longer applies is dropped + toast).
//  - Own echo (id matches): applied to confirmed, removed from pending.
//  - 409: that batch is dropped from pending, display recomputed, toast.
//  - An edit still being made (a key held down) is the last of `pending`, not sent until it is over (`holdLocal`).
//  - Re-sync (reconnect, gap): serialized, latest wins; confirmed = fresh server state; pending batches whose
//    POST already succeeded are already in it and are dropped (their later echo is dropped by revision, R30).
import { create, type StoreApi, type UseBoundStore } from 'zustand'
import { applyOps, projectAs, withIds, type Actor, type Clipboard, type Comment, type Op, type OpState, type Project, type Sequence } from '@ovs/project'
import { api as realApi, ApiError, type Api } from './api'
import { plainError, plainRefusal, type Refused } from './errors'
import type { ReleaseNotes, UpdateState } from './desktop'
import type { LookEntry } from './looks'
import type { TechniqueEntry } from './techniques'
import { readStyleList, styleNews, type StyleList, type StyleNews, type StyleWhat } from './styleList'
import { keepSwitch, keptSwitch, type EditSwitch, type Tool } from './timeline/tools'
import { loadThemePref, saveThemePref, type Theme, type ThemePref } from './theme'
import { en } from './i18n/en'
import { loadLangPref, MESSAGES, saveLangPref, type Lang, type LangPref } from './i18n/prefs'
import { viewOf, type RecordingView } from './recorder/bridge'
import { applyChat, EMPTY_CHAT, NO_CONTROL, NO_CONVERSATIONS, type AgentSettings, type Chat, type ChatEvent, type Control, type ControlEvent, type Conversations, type ConversationsEvent } from './chat'
import { agentName, type ConnectedAgent } from './agents'
import { takenOff } from './takenOff'
import { voiceTake } from './voice/taking'

/** The conflict toast in English (tests); the store shows it in the current language. */
export const TOAST_CONFLICT = en.store.editFailed(en.errors.code.StaleVersion)
/** Window event carrying an `account` core event to Settings > Accounts and the model store. */
export const ACCOUNT_EVENT = 'ovs:account'
/** Sent on `window` when the recent projects changed (home/recent.ts). */
export const RECENT_EVENT = 'ovs:recent'
/** Window event: the user's looks changed (a `looks` core event); the Generate tab and Settings read them again. */
export const LOOKS_EVENT = 'ovs:looks'
/** Window event: the user's techniques changed (a `techniques` core event); Generate and Settings read them again. */
export const TECHNIQUES_EVENT = 'ovs:techniques'
/** Window event: the effects to choose from changed (an `effects` core event); whoever lists them reads them again. */
export const EFFECTS_EVENT = 'ovs:effects'
/** How long the files of one change to the effects (a folder effect's page, script and style written together) are
 *  gathered before the preview reloads: one reload per effect, not one per file. */
export const EFFECT_COALESCE_MS = 150

/** The effect a file under `effects/` belongs to (`effects/<name>.html`, or the folder `effects/<name>` for any
 *  file in it), or null for any other path; hidden names (`.cache`, `.x.html`) are no effect (the catalog skips
 *  them too). */
export function effectOfFile(path: string): string | null {
  const parts = path.split('/')
  if (parts[0] !== 'effects' || parts.length < 2 || !parts[1] || parts[1].startsWith('.')) return null
  return parts.slice(0, 2).join('/')
}
/** The codes of a download Hugging Face refused for want of the account (connect, connect again, accept the terms,
 *  a token that cannot read gated models): connecting makes those answers stale. */
export const ACCOUNT_REFUSALS = ['NeedsAccount', 'AcceptTerms', 'NoGatedAccess']

/** The account answer says gated models can be downloaded now: connected, and not found revoked or expired. */
export const accountUsable = (a: { connected?: boolean; invalid?: boolean; expired?: boolean } | null | undefined): boolean =>
  !!a?.connected && !a.invalid && !a.expired
export const HUMAN: Actor = { kind: 'human', name: 'user' }

export type Job = { id: string; kind: string; label: string; /** What it works on, for a line in the user's language. */ subject?: string; state: string; progress: number; etaSec: number | null; error: string | null; /** A download Hugging Face refused: `NeedsAccount`, `AcceptTerms` or `NoGatedAccess`; the page to open and the settings section, each only when there is one. */ errorCode?: string; errorUrl?: string; errorSettings?: string; /** A waiting job's place in its queue, once that was changed. */ place?: number; /** The queue it goes through (`gpu`: one at a time). */ lane?: string; /** The agent that asked for it; absent when the person did. */ by?: string; endedAt?: number | null; result: unknown; log: string[] }
export type AgentInfo = ConnectedAgent
/** A box on the frame, 0..1 of the output picture. */
export type FrameBox = { x: number; y: number; w: number; h: number }
/** What a VFX action points at (0..1 of the frame): clicks (keep or leave out) or a box. */
export type PickPoint = { x: number; y: number; keep: boolean }
export type PickTarget = { points: PickPoint[] } | { box: FrameBox }
/** The Select tool's picking session on a clip (VFX): the engine keeps SAM loaded; `mask` is the latest result.
 *  `session` is null while SAM loads: a click made then waits in `queued` and is sent once it is ready. `frame` is the
 *  picture SAM picks on (a project path), shown over the clip while the tool is open, so what is clicked is what is
 *  picked. */
export type VfxPick = {
  item: string
  session: string | null
  mask: string | null
  /** Timeline seconds of the frame picked on. */
  atSec: number
  frame?: string
  /** How a steadied clip moves the frame: shares of its width and height, radians, times larger. */
  steadied?: { x: number; y: number; turn: number; size: number } | null
  queued?: PickTarget | null
  /** Which start this is: a start that answers after Cancel (or after another start) is stopped, not shown. */
  attempt?: number
}
/** What Remove object acts on: the subject picked with the Select tool, or the found object chosen in the list. */
export type VfxTarget = { item: string; target: PickTarget; atSec: number; from: 'pick' | 'find'; /** A found object's number. */ n?: number }
/** A found object the preview marks with its box and number (the one pointed at in the list, else the chosen one). */
export type VfxShow = { item: string; box: FrameBox; n: number }
/** What a guide picture is (plan 2d, Decision 1): a ControlNet's map, or a reference picture for an IP-Adapter. */
export type GuideKind = 'pose' | 'depth' | 'edges' | 'softedge' | 'normal' | 'reference'
/** A guide in the Generate tab (Decision 11), as the form holds it: where its picture comes from, the map made from it
 *  (`map`: the control map asset; for a reference, the picture itself), the job making it, and how strongly it steers.
 *  A number field that is empty while the person types is `null` (it blocks Generate). */
export type Guide = {
  key: string
  kind: GuideKind
  /** Where its picture comes from; `map`: a control map already in the project, used as it is. */
  source: 'frame' | 'asset' | 'file' | 'map'
  /** The picture in Media (or the imported file) the map is made from. */
  asset?: string
  /** The pose detector's recipe id (ViTPose by default). */
  detector?: string
  map?: string
  /** The job making the map (or grabbing the frame). */
  job?: string
  strength: number | null
  start: number | null
  end: number | null
}
/** One chosen LoRA in the Generate form. A number field that is empty while the person types is `null`. */
export type LoraRow = { id: string; /** Its name when added, for a row whose add-on is gone. */ name?: string; strength: number | null }
/** The Generate tab's form, kept in the store so a recipe card can fill it (Change the prompt…): the chosen model, and
 *  per model its field values and LoRA rows (its guides are `guides`). */
export type GenerateForm = {
  chosen: string | null
  values: Record<string, Record<string, unknown>>
  picked: Record<string, LoraRow[]>
  /** The look chosen in the picker (stage 3b): its model is `chosen`; what it sets is not in the fields. */
  look?: string | null
}
/** The Generate tab's Technique view (stage 3c): whether it is shown (the Model | Technique switch), the chosen
 *  technique, its field values per technique, and the job its Run started last. */
export type TechniqueForm = {
  on: boolean
  chosen: string | null
  values: Record<string, Record<string, unknown>>
  /** The job Run started last, and for which technique (its line shows under that one only). */
  ran: { job: string; technique: string } | null
}
export const NO_TECHNIQUE_FORM: TechniqueForm = { on: false, chosen: null, values: {}, ran: null }
/** A Make again the core refused because versions (variants) of parts on the card are not installed (409
 *  `VariantMissing`): the dialog lists them and offers to install the one version (`install`: only the main denoiser
 *  of a family OVS made from a Hugging Face repository can be installed by version), else to open the model in the
 *  library, or to use what is here (not exact). */
export type AgainAsk = {
  asset: string
  model: string
  modelName: string
  missing: { part: string; variant: string }[]
  install: { repo: string; variant: string } | null
}
/** The control editor over the preview: the map it edits, and the guide whose strength its bar shows. */
export type ControlEdit = {
  asset: string
  model?: string
  key?: string
  /** The editor holds pose edits not sent yet (Done): Generate waits for Done or Cancel. */
  dirty?: boolean
}
/** A mask a job made but could not put on its clip; the user may apply it. */
export type VfxOffer = { id: string; item: string; sequence: string; asset: unknown; by: string; at: number }
/** An agent's request to install a model OVS has not verified; only the user answers it. */
/** An agent-made model the user is asked about: everything it downloads, its licence and the code the agent wrote. */
export type AgentModelRequest = {
  model: string
  name: string
  files: { repo: string; path: string; gb: number }[]
  /** Of `totalGb`, the Python packages that are not here yet, PyTorch among them. */
  envGb?: number
  totalGb: number
  /** Packages come along whose size is not known: they are not in `totalGb`. */
  more?: boolean
  packages: string[]
  torch: string
  license: string
  commercial: boolean | null
  /** The code the user is shown: `adapter.py`, or an agent-made family's `family.py` (`code`). */
  adapter: string
  /** An agent-made family: its code runs inside the OVS engine. */
  code?: boolean
}
export type ModelApproval = {
  id: string
  repo: string
  name: string
  /** All that a yes fetches on this PC. */
  sizeGb: number
  /** Packages come along whose size is not known: they are not in `sizeGb`. */
  more?: boolean
  remoteCode: boolean
  client: string
  at: number
  /** `agentModel`: a model the user's agent made (`agent`); `agentFamily`: a family it wrote, whose code runs in the
   *  OVS engine (`agent`); `scenePackage`: an npm package for the project's scenes (`name` is `package 1.2.3`, the exact
   *  version);
   *  `addon`: a LoRA, ControlNet or IP-Adapter (`addon`); `untried`: an entry of the model collection nobody tried on
   *  this kind of PC; otherwise a Hugging Face install. */
  kind?: 'untried' | 'hf' | 'agentModel' | 'agentFamily' | 'scenePackage' | 'addon'
  /** `hf` of a repository OVS makes a family of: the version the agent asked for (none: the one this PC takes). */
  version?: string
  agent?: AgentModelRequest
  addon?: AddonAsk
  /** `scenePackage`: who published that version on npm, and how many packages come along. */
  package?: { publisher: string | null; along: number }
}
/** An agent's request to install an add-on, as the user is asked about it. `preview` is a core route (fetch it with
 *  the API token). */
export type AddonAsk = {
  id: string
  name: string
  kind: 'lora' | 'controlnet' | 'ipadapter'
  label: { use: 'nonCommercial' | 'check' | 'commercial'; credit: boolean }
  licence: string
  licenceName?: string
  bytes: number
  page: string
  preview?: string
  adult: boolean
  gated: boolean
  family: string
  verified?: string
  file?: string
  /** The files it would download (paths in the repository). */
  files: string[]
}
/** Agents at work (spec: agent chains): while `editing` is not empty the user's project edits wait; `stopped` after Stop. */
export type AgentWork = {
  /** `side`: the chat here or an agent in its own app; absent when the agent did not say. */
  editing: { actor: string; runId: string; description: string; sinceSec: number; side?: 'inApp' | 'external' }[]
  stopped: { by: string; at: number; runs: string[] } | null
  /** When the studio heard it (ms), so how long a run has been open keeps counting. */
  heardAt?: number
}
export const NO_AGENT_WORK: AgentWork = { editing: [], stopped: null }
/** Another timeline as people know it. */
export const sequenceNameOf = (id: string): string => useStudio.getState().sequences.get(id)?.name ?? id
/** An agent is editing: project edits wait (comments, playback and the side panels do not). */
export const agentBusy = (s: { agentWork: AgentWork }): boolean => s.agentWork.editing.length > 0
export type HistoryEntry = { id: string; actor: Actor; runId: string | null; description: string; at: string; undone: boolean; undoOf?: { entryId: string } | { runId: string }; /** The file names of the assets it added (an import's files). */ files?: string[]; /** The file whose marked part is all it changed. */ marks?: string }
export type HistoryRun = { id: string; actor: Actor; description: string; startedAt: string; endedAt: string | null; side?: 'inApp' | 'external' }
export type History = { entries: HistoryEntry[]; runs: HistoryRun[] }
export type StudioComment = Comment & { sequence: string }
export type OpsEvent = { type: 'ops'; actor: Actor; ops: Op[]; touched: Record<string, number>; clientBatchId?: string; rev: number }
/** A yes-or-no question for the user (askConfirm). */
export type ConfirmAsk = { text: string; ok: string; /** The no button's words (default Cancel). */ cancel?: string; /** The answer deletes or discards. */ danger?: boolean; resolve: (yes: boolean) => void }
/** What GET /api/render/licences says about the video (Decision 16), asked before a render (LicenceCheckDialog). */
export type LicenceNotes = {
  status: { use: 'commercial' | 'check' | 'nonCommercial'; credit: boolean }
  items: { name: string; licence: string; label: { use: 'commercial' | 'check' | 'nonCommercial'; credit: boolean }; page?: string; why: 'bfl' | 'nc' | 'unknown' }[]
  credits: string[]
}
export type LicenceAsk = { notes: LicenceNotes; resolve: (go: boolean) => void }

/** Why the project's last save failed (core: saving.rs). The core tries again by itself. */
export type SaveProblem = { code: 'diskFull' | 'noAccess' | 'folderGone' | 'other'; message: string }

export type CoreEvent =
  | OpsEvent
  | { type: 'job'; job: Job }
  | { type: 'comments'; sequence: string }
  | { type: 'agents'; agents: AgentInfo[] }
  | { type: 'pending_edits'; count: number }
  | { type: 'model_approvals'; approvals: ModelApproval[] }
  | { type: 'vfx_offers'; offers: VfxOffer[] }
  | ConversationsEvent
  /** I6: carries the new/changed entry summaries and runs to merge; without them, reload the summary. */
  | { type: 'history'; entries?: HistoryEntry[]; runs?: HistoryRun[] }
  | { type: 'project'; rev: number }
  /** A save ended: every edit up to `rev` is in the project's folder, or (`problem`) the ones after it are not. */
  | { type: 'save'; rev: number; problem: SaveProblem | null }
  | ({ type: 'agent_work' } & AgentWork)
  /** Timeline `sequence` was opened (here, in another window, by an agent or an undo). */
  | { type: 'timeline'; sequence: string }
  /** The recent projects changed, or a drive answered whether its projects are there (home/recent.ts reads them again). */
  | { type: 'recent' }
  /** The account with another service changed (a sign-in ended: `signIn`; a token saved, a disconnect, a check);
   *  Settings > Accounts and the model store listen (`ovs:account`). */
  | { type: 'account'; provider: string; signIn?: string; account: unknown; error?: { code: string; message: string } }
  /** A scene file was written: a preview showing it reloads it. */
  | { type: 'scene'; src: string; version: string }
  /** The effects to choose from changed (an effect page written or copied in, an effect kept or removed). */
  | { type: 'effects' }
  /** A file of an effect page was written or changed on disk (`path`: `effects/…`): a preview running it reloads. */
  | { type: 'effect'; path: string; version: string }
  /** The recording changed (or none), and whether a recorder (the desktop app's) is connected. */
  | { type: 'recording'; recording: unknown; recorder: boolean }
  /** A recording that waited for its project (saved while that project was not open) was added to it. */
  | { type: 'recording_added'; id: string; project: string; projectName?: string | null }
  /** For the recorder window only: the studio ignores it. */
  | { type: 'recorder_command' }
  /** The user's looks changed (saved, renamed or removed, by anyone): the looks are read again (`ovs:looks`). */
  | { type: 'looks' }
  /** The user's techniques changed (saved, renamed or removed, by anyone): read again (`ovs:techniques`). */
  | { type: 'techniques' }
  /** The user's styles changed (saved, edited, renamed, imported or removed); `actor` who changed them: an agent's
   *  change brings a toast naming the style, with Open. */
  | { type: 'styles'; actor?: Actor | null; style?: string; what?: StyleWhat }
  | ChatEvent
  | ControlEvent

/** I6: the history without each entry's ops (the studio never needs them). */
export const HISTORY_URL = '/api/history?summary=1'

/** Upserts entries and runs by id; new ones are appended in arrival order. */
export function mergeHistory(h: History, entries: HistoryEntry[], runs: HistoryRun[]): History {
  const upsert = <T extends { id: string }>(list: T[], add: T[]): T[] => {
    if (!add.length) return list
    const at = new Map(list.map((x, i) => [x.id, i]))
    const out = [...list]
    for (const x of add) {
      const i = at.get(x.id)
      if (i === undefined) {
        at.set(x.id, out.length)
        out.push(x)
      } else out[i] = x
    }
    return out
  }
  return { entries: upsert(h.entries, entries), runs: upsert(h.runs, runs) }
}

/** A section of the library (workspace/panels.tsx), by its id. */
export type SideTab = 'media' | 'generate' | 'captions' | 'vfx' | 'edits' | 'history' | 'jobs' | (string & {})
/** Project-bar actions that need a path (a system picker in the desktop app, else a typed path). */
export type PathAction = 'open' | 'new' | 'import' | 'render'

/** The timeline's in / out range in frames; `out` is the first frame after it (as a clip's end is). */
export type TimelineRange = { in: number; out: number }

export interface StudioState {
  /** The in / out range of the sequence shown, and whether playback loops (timeline/marks.ts). This window's own: never
   *  in the project, and each sequence has its range while the window is open. */
  range: TimelineRange | null
  loop: boolean
  /** The preview is playing (either way). */
  playing: boolean
  /** With the size of the open timeline, where that one has its own. */
  project: Project | null
  dir: string | null
  /** A newly opened project's history is on its way: History shows its rows' shape until the side read lands. */
  historyWaiting: boolean
  sequences: Map<string, Sequence>
  currentSequence: string | null
  playhead: number
  selection: string[]
  /** The chosen transitions, by the item before each cut (timeline/cuts.ts). Choosing them lets the clips go, and back. */
  cuts: string[]
  /** The timeline's tool and switches (timeline/tools.ts), and what was cut or copied on it: this window's own. */
  tool: Tool
  snapping: boolean
  linking: boolean
  closeGaps: boolean
  clipboard: Clipboard | null
  /** Where the playhead was when it was copied, counted from the first copied one's start. */
  clipboardAt: number
  jobs: Job[]
  /** Failed jobs Hugging Face refused for want of the account, hidden once the account is connected. */
  hiddenRefusals: string[]
  comments: StudioComment[]
  history: History
  agents: AgentInfo[]
  modelApprovals: ModelApproval[]
  vfxPick: VfxPick | null
  vfxTarget: VfxTarget | null
  vfxShow: VfxShow | null
  vfxOffers: VfxOffer[]
  /** The Generate tab's guides, by model id (kept when the tab is left: the control editor works on them). */
  guides: Record<string, Guide[]>
  /** The Generate tab's form (model, values, LoRAs). */
  generateForm: GenerateForm
  /** Bumped to move focus to the Generate form's prompt (a recipe card filled it). */
  generateFocus: number
  /** The job the Generate button started last, with the form and the model's guides as they were then: its "done"
   *  line shows only while it is the model's latest job and neither has changed since. */
  generateRan: { job: string; form: GenerateForm; guides: Guide[] | undefined } | null
  /** The asset whose recipe card the Media tab shows in place of its list (Show recipe), or null. */
  recipeView: string | null
  /** A Make again waiting for the user: install the missing version, or use what is here. */
  againAsk: AgainAsk | null
  /** The looks (`GET /api/looks`, with this project's pins), or null before they are read (looks.ts). */
  looks: LookEntry[] | null
  /** Save as look…: the asset whose card is being saved, while its name is asked (SaveLookDialog). */
  saveLook: { asset: string } | null
  /** The Generate tab's Technique view (switch, chosen technique, its values). */
  techniqueForm: TechniqueForm
  /** The techniques (`GET /api/techniques`, with this project's pins), or null before they are read (techniques.ts). */
  techniques: TechniqueEntry[] | null
  /** The styles (`GET /api/styles`, with this project's pin), or null before they are read: read with the side reads
   *  (a load, a re-sync) and on every `styles` event (an agent's change is named from the event's id and this list). */
  styles: StyleList | null
  /** Save as technique…: the asset whose pipeline card is being saved, while its name is asked (SaveTechniqueDialog). */
  saveTechnique: { asset: string } | null
  /** Save as style…: its name is being asked (SaveStyleDialog). */
  saveStyle: boolean
  /** The control editor's map, while it is open over the preview. While it is open the playhead stays put. */
  controlEdit: ControlEdit | null
  /** When a playhead move was last refused because the control editor is open (0: never): the transport's hint. */
  playLockHint: number
  toast: string | null
  /** What the toast is about, when it says a result is ready or a pin moved: it lives as Generate's done line does
   *  (until the next job starts or a form changes) and goes when an undo takes its subject away ([`toastGone`]). */
  toastAbout: ToastAbout | null
  tab: SideTab
  /** An edit made here has not been answered by the core yet. */
  saving: boolean
  /** Edits the core has are not in the project's folder yet, and why the last save failed when it did. */
  unsaved: boolean
  saveProblem: SaveProblem | null
  /** The floating agent's chat window is open (AgentDock). */
  agentOpen: boolean
  /** A request for the agent its message box starts with (e.g. the model library's Ask the agent); taken once. */
  agentDraft: string | null
  /** A request to paste into the agent's own app, until the user is done with it. */
  handedRequest: string | null
  /** The agent's settings as the core has them; null until read. */
  agentSettings: AgentSettings | null
  /** A reply came (live, not a transcript loaded whole) while the agent window was closed: the orb shows a dot. */
  chatUnread: boolean
  /** The user stopped the turn that runs or ran last: the orb gives no sign of work done. */
  chatStopped: boolean
  /** The agent's conversations of the open project (or the welcome screen), and the open one. */
  conversations: Conversations
  /** A question waiting for a yes or no (ConfirmDialog). */
  confirm: ConfirmAsk | null
  /** The licence check waiting for Render anyway or Cancel (LicenceCheckDialog). */
  licenceCheck: LicenceAsk | null
  /** The shell's updater: what it is doing (in-app updates). */
  update: UpdateState
  /** Later was picked on the ready strip: hidden until the next start. */
  updateLater: boolean
  /** The user asked to check (Help › Check for updates): the next outcome is told in a toast. */
  updateAsked: boolean
  /** Release notes to show once after an update. */
  whatsNew: ReleaseNotes | null
  /** The typed-path prompt shown (outside the desktop app), or null. */
  pathPrompt: PathAction | null
  /** The New project dialog is open (name, folder, format, frame rate). */
  newProjectOpen: boolean
  /** The project File > Save a copy makes one of, while its dialog is open. */
  saveCopyOf: { dir: string; name: string } | null
  /** The Render video dialog is open (size, quality, where). */
  renderOpen: boolean
  /** Dark / light mode: the user's choice, and what it resolves to now (System follows the OS). */
  theme: ThemePref
  resolvedTheme: Theme
  /** UI language: the user's choice, and what it resolves to now (System follows the OS). */
  language: LangPref
  lang: Lang
  /** The in-app agent chat. */
  chat: Chat
  /** Who edits the project: Claude in OVS or the desktop app. */
  control: Control
  /** Agents at work and whether the user stopped them. */
  agentWork: AgentWork
  /** Developer mode (spec: developer mode): on, the version and the OVS source folder; null until read. */
  developer: { on: boolean; version: string; sourceDir: string | null } | null
  /** The current recording as the core sees it (asking, counting down, recording…), or null. */
  recording: RecordingView | null
  /** A recorder is connected (the desktop app's recorder window): Record can be offered. */
  recorderAvailable: boolean
  /** Reads developer mode from the core. */
  loadDeveloper(): Promise<void>
  /** The latest write of each scene file (`scenes/…`), so the preview reloads a scene written again. */
  sceneVersions: Record<string, string>
  /** The latest change of each effect page (`effects/x.html`, or a folder effect `effects/x` for any of its files),
   *  so a preview running it reloads it. */
  effectVersions: Record<string, string>
  load(): Promise<void>
  /** `name`: what History calls it, for an edit that its ops do not say well (timeline/editNames.ts). */
  applyLocal(ops: Op[], name?: string): Promise<void>
  /** Whether edits wait now because an agent works. If so the user is told: whoever asks has an edit that is not made. */
  refusedNow(): boolean
  /** An edit still being made, as while a key that moves a clip is held down: shown like any other, sent as one by
   *  `sendHeld`. `make` gives all of it, on the sequences as they are without it; the next call with the same `id` makes
   *  it anew (`going`), unless it was sent meanwhile. An edit with another id, any other edit and undo send it first. */
  holdLocal(id: string, make: (sequences: ReadonlyMap<string, Sequence>, going: boolean) => Op[], name?: string): void
  /** Done once the core has answered every edit made until now: undo then takes back the last one. */
  sendHeld(): Promise<void>
  handleEvent(e: CoreEvent): void
  /** Re-fetches jobs, comments, history and agents (used after local comment / undo / send actions). */
  refreshSide(): Promise<void>
  /** Re-fetches server state (serialized; latest wins). */
  resync(): Promise<void>
  /** Resolves when any in-flight re-sync has finished (tests, shutdown). */
  whenIdle(): Promise<void>
  setPlayhead(frame: number): void
  setSelection(ids: string[]): void
  setCuts(ids: string[]): void
  setTool(tool: Tool): void
  /** Turns one of the timeline's switches over, and keeps it. */
  toggleEdit(what: EditSwitch): void
  /** `told`: the core is being told; what it says of openings before this one is old until then (null: it refused). */
  setCurrentSequence(id: string, told?: Promise<unknown>): void
  /** Shows a timeline without making it the open one: while a voice is recorded for it. */
  showSequence(id: string): void
  setTab(tab: SideTab): void
  setAgentOpen(open: boolean): void
  toggleAgent(): void
  /** Opens the agent window with `text` in its message box, for the user to send or change. */
  askAgent(text: string): void
  loadAgentSettings(): Promise<void>
  /** Saves some of them; false when the core refused (said in a toast). */
  saveAgentSettings(patch: Partial<AgentSettings>): Promise<boolean>
  setPathPrompt(p: PathAction | null): void
  setNewProjectOpen(open: boolean): void
  setSaveCopyOf(of: { dir: string; name: string } | null): void
  setRenderOpen(open: boolean): void
  setTheme(t: ThemePref): void
  setLanguage(l: LangPref): void
  dismissToast(): void
  showToast(message: string, about?: ToastAbout): void
}

/** A toast's subject: the assets it says are made, the technique pin it says moved, the style an agent changed (its
 *  Open shows Settings › Styles at that style; `id` null: at the list), or the project a recording waits for (its Open
 *  opens that project), or the tracks that held a ripple up (its button leaves them out of it and closes the gap: act.ts;
 *  `by` is the command whose key does it too, pressed again while the playhead is at `at`), or what can be done next (its
 *  button does it). */
export type ToastAbout = { assets?: string[]; pin?: { technique: string; version: number }; style?: { id: string | null }; open?: { dir: string }; leaveOut?: () => void; offer?: { label: string; run: () => void }; /** The timeline it is about. */ timeline?: string; by?: 'delete' | 'deleteClose' | 'trimBefore' | 'trimAfter'; at?: number }

/** The toast when an agent changed the styles, in the user's language. */
export function styleToast(who: string, news: StyleNews, m: (typeof MESSAGES)[Lang]): string {
  const t = m.styles.agentChanged
  switch (news.kind) {
    case 'edited':
      return news.change ? t.edited(who, news.name, news.version, news.change) : t.editedOnly(who, news.name, news.version)
    case 'made':
      return t.made(who, news.name)
    case 'imported':
      return t.imported(who, news.name)
    case 'renamed':
      return t.renamed(who, news.name)
    case 'changed':
      return t.changed(who, news.name)
    case 'removed':
      return t.removed(who)
    default:
      return t.some(who)
  }
}

const MAKING = ['generate', 'pipeline']

/** The assets a finished job made (its result's `assets`). */
export const madeBy = (j: Job): string[] => {
  const a = (j.result as { assets?: unknown } | null)?.assets
  return Array.isArray(a) ? a.filter((x): x is string => typeof x === 'string') : []
}

/** Whether the toast about `about` should go between `prev` and `s` (the toast itself unchanged): a job that makes
 *  something started, the Generate or Technique form's choice or values changed, the assets it names left the project
 *  (all of them), the timeline it names was deleted, or the technique pin it names is no longer at its version. */
export function toastGone(about: ToastAbout, s: StudioState, prev: StudioState): boolean {
  // An agent's change of the styles is not about this project's work: it stays until it is read (or replaced).
  if (about.style || about.open) return false
  if (s.jobs !== prev.jobs && s.jobs.some((j) => MAKING.includes(j.kind) && !prev.jobs.some((p) => p.id === j.id))) return true
  const g = s.generateForm, pg = prev.generateForm
  if (g.chosen !== pg.chosen || g.values !== pg.values || g.look !== pg.look) return true
  const t = s.techniqueForm, pt = prev.techniqueForm
  if (t.chosen !== pt.chosen || t.values !== pt.values) return true
  if (about.timeline && prev.sequences.has(about.timeline) && !s.sequences.has(about.timeline)) return true
  if (s.project === prev.project || !s.project) return false
  const assets = about.assets ?? []
  // Gone now, having been there (a result whose import has not reached the project yet is not gone).
  if (assets.some((id) => prev.project?.assets[id]) && assets.every((id) => !s.project!.assets[id])) return true
  const pin = about.pin
  return !!pin && s.project.techniquePins?.[pin.technique]?.version !== pin.version
}

/** `rev`: the server revision our POST reply reported (null until it arrives). `maybeIn`: kept across a re-sync while unanswered, so the snapshot may already contain it. */
type Pending = { id: string; ops: Op[]; rev: number | null; maybeIn: boolean }

/** A folder's last name (`C:\\work\\Intro` → `Intro`). */
const folderName = (dir: string): string => dir.split(/[\\/]/).filter(Boolean).at(-1) ?? dir

const newBatchId = (): string => globalThis.crypto?.randomUUID?.() ?? `b${Date.now().toString(36)}${Math.random().toString(36).slice(2, 10)}`

/** What held the project left behind (asset ids, its toast): cleared when another project, or none, is open. */
const LEFT_PROJECT = {
  guides: {},
  controlEdit: null,
  recipeView: null,
  againAsk: null,
  saveLook: null,
  saveTechnique: null,
  saveStyle: false,
  generateForm: { chosen: null, values: {}, picked: {} },
  techniqueForm: NO_TECHNIQUE_FORM,
  generateRan: null,
  toast: null,
  toastAbout: null,
  // What was copied shows the left project's media.
  clipboard: null,
  // Effect versions name the left project's effect files.
  effectVersions: {},
  // What was chosen in the left project, its play and its place.
  selection: [],
  cuts: [],
  playing: false,
  playhead: 0,
  vfxPick: null,
  vfxTarget: null,
  vfxShow: null,
} satisfies Partial<StudioState>

/** No project open (the welcome screen). */
const noProject = () =>
  ({
    project: null,
    dir: null,
    sequences: new Map<string, Sequence>(),
    currentSequence: null,
    selection: [],
    playhead: 0,
    vfxPick: null,
    history: { entries: [], runs: [] },
    unsaved: false,
    saveProblem: null,
  }) satisfies Partial<StudioState>

export function createStudioStore(api: Api): UseBoundStore<StoreApi<StudioState>> {
  let confirmed: OpState | null = null
  /** The project with its own size, and as the open timeline shows it (`shownAs`). */
  let whole: Project | null = null
  let sized: { of: Project; size: { width: number; height: number }; shown: Project } | null = null
  /** Server revision (R30) that `confirmed` reflects. */
  let confirmedRev = 0
  /** The newest revision in the project's folder; and the last `save` event since a snapshot was asked for. */
  let savedRev = 0
  let heardSave: Extract<CoreEvent, { type: 'save' }> | null = null
  /** The timeline that is open, as the core last said. It can be one whose making is still on its way here. */
  let opened: string | null = null
  /** A timeline opened here that the core does not know of yet, and those it said were opened meanwhile. */
  let opening: { id: string; heard: string[] } | null = null
  let pending: Pending[] = []
  /** The batch in `pending` that is still being made, and which edit it is. */
  let held: { of: string; batch: Pending; name: string | undefined } | null = null
  let idle: Promise<void> = Promise.resolve()
  let syncing: Promise<void> | null = null
  let syncAgain = false
  /** `ops` events that arrived while a snapshot was being fetched; replayed (rev order) after it lands. */
  let buffered: OpsEvent[] = []
  /** `recording` events applied so far (load() keeps its own read only when none came meanwhile). */
  let recordingEvents = 0
  /** Effect changes not yet told (effect → its newest file version), the project they came from, and the timer that
   *  tells them: a burst from one project never lands in the next. */
  let effectChanges: Record<string, string> = {}
  let effectChangesDir: string | null = null
  let effectTimer: ReturnType<typeof setTimeout> | null = null

  const store = create<StudioState>()((set, get) => {
    const dropPending = (id: string | undefined) => {
      if (id) pending = pending.filter((p) => p.id !== id)
    }

    /** Whether an edit the core took (or one it answered, its echo still to come) is not in the project's folder yet. */
    const unsaved = (): boolean => confirmed !== null && (confirmedRev > savedRev || pending.some((p) => p.rev !== null && p.rev > savedRev))

    /** The toast of an edit that was refused, by the core or because it no longer applies here. */
    const editRefused = (r: Refused) => {
      const m = MESSAGES[get().lang]
      return { toast: m.store.editFailed(plainRefusal(r, m)), toastAbout: null }
    }

    /** The user's edits wait while an agent works. One that was made all the same says so: it is gone. */
    const agentRefused = () => editRefused({ code: 'AgentWorking', message: '' })

    /** `batches` on top of confirmed: the state, those that apply, and why the last that does not was refused. */
    const replay = (from: OpState, batches: readonly Pending[]) => {
      let state = from
      const kept: Pending[] = []
      let refused: Refused | null = null
      for (const p of batches) {
        const r = applyOps(state, p.ops, HUMAN, new Map())
        if (r.ok) {
          state = r.state
          kept.push(p)
        } else if (!p.maybeIn) refused = r.error
      }
      return { state, kept, refused }
    }

    /**
     * Display state = pending re-applied onto confirmed. A batch whose reply rev is <= confirmedRev is already in
     * confirmed and is dropped first (no replay, no toast). Of the rest, one that no longer applies is dropped; that
     * toasts unless `quiet` or the batch may already be inside a snapshot (`maybeIn`).
     */
    /** The project as the open timeline shows it, the same object as long as nothing about it changes. */
    const shownAs = (sequences: OpState['sequences'], id: string | null): Project => {
      const size = sequences.get(id ?? '')?.size
      if (!size) return whole!
      if (sized?.of !== whole || sized.size.width !== size.width || sized.size.height !== size.height) sized = { of: whole!, size, shown: projectAs(whole!, { size }) }
      return sized.shown
    }

    const open = (id: string): void => set({ currentSequence: id, ...(whole && whole.id === get().project?.id ? { project: shownAs(get().sequences, id) } : {}) })

    /** The core says which timeline is open. */
    const follow = (id: string): void => {
      opened = id
      // While the project is read again, the answer says which one is open; this may be newer.
      if (syncing) syncAgain = true
      else if (get().sequences.has(id) && !voiceTake(get())) open(id)
    }

    const rebase = (quiet = false): void => {
      if (!confirmed) return
      pending = pending.filter((p) => p.rev === null || p.rev > confirmedRev)
      const { state: cur, kept, refused } = replay(confirmed, pending)
      pending = kept
      const has = (id: string | null) => id !== null && cur.sequences.has(id)
      // A voice is being recorded: it is said to the timeline that plays, whatever an agent opens meanwhile.
      const said = voiceTake(get()) ? get().currentSequence : null
      const cs = has(said) ? said : has(opened) ? opened : has(get().currentSequence) ? get().currentSequence : cur.project.mainSequence
      whole = cur.project
      set({
        project: shownAs(cur.sequences, cs),
        sequences: cur.sequences,
        currentSequence: cs,
        unsaved: unsaved(),
        ...(refused && !quiet ? editRefused(refused) : {}),
      })
    }

    /** Applies one event to confirmed. 'gap' = we cannot continue from here and need a snapshot. */
    const consume = (e: OpsEvent): 'ok' | 'gap' => {
      if (!confirmed) return 'gap'
      if (typeof e.rev !== 'number' || e.rev > confirmedRev + 1) return 'gap'
      if (e.rev <= confirmedRev) {
        dropPending(e.clientBatchId) // already inside what we have; if it was ours it is confirmed
        return 'ok'
      }
      const r = applyOps(confirmed, e.ops, e.actor, new Map())
      if (!r.ok) return 'gap'
      confirmed = r.state
      confirmedRev = e.rev
      dropPending(e.clientBatchId)
      return 'ok'
    }

    /** The core says no project is open. False when it did not say: the project is asked for then. */
    const noneOpen = () =>
      api
        .get<{ project?: string | null }>('/api/health')
        .then((h) => h.project === null)
        .catch(() => false)

    /** Reads something of the open project again after an event; not once it is closed, whose own event can come later. */
    const readOfProject = async <T>(path: string, take: (r: T) => void): Promise<void> => {
      if (!(await noneOpen())) take(await api.get<T>(path))
    }

    /** A consistent snapshot: the project and every sequence must carry the same revision, else refetch. Null with no project open. */
    const fetchServerState = async (): Promise<(OpState & { dir: string; rev: number; savedRev?: number; saveProblem?: SaveProblem; openSequence?: string }) | null> => {
      for (;;) {
        // With no project open the core refuses what is one's, and the browser writes each refusal in its console as an error.
        if (await noneOpen()) return null
        const { dir, project, rev, savedRev, saveProblem, openSequence } = await api.get<{ dir: string; project: Project; rev: number; savedRev?: number; saveProblem?: SaveProblem; openSequence?: string }>('/api/project')
        const sequences = new Map<string, Sequence>()
        let consistent = true
        await Promise.all(
          project.sequenceIds.map(async (id) => {
            const { rev: r, ...seq } = await api.get<Sequence & { rev: number }>(`/api/sequence/${encodeURIComponent(id)}`)
            if (r !== rev) consistent = false
            sequences.set(id, seq as Sequence)
          }),
        )
        if (consistent) return { dir, project, sequences, rev, savedRev, saveProblem, openSequence }
      }
    }

    /** One re-sync at a time; a second request mid-fetch makes it run again, so the last fetch wins. Events arriving mid-fetch are buffered, not restarts. */
    const resync = (): Promise<void> => {
      syncAgain = true
      if (syncing) return syncing
      syncing = (async () => {
        try {
          while (syncAgain) {
            syncAgain = false
            heardSave = null
            const fresh = await fetchServerState().catch((e: unknown) => {
              if (e instanceof ApiError && e.error.code === 'NoProject') return null
              throw e
            })
            if (syncAgain) continue // another re-sync was requested during the fetch
            if (!fresh) {
              // No project open (closed here or in another window): the welcome screen, with nothing of the last one.
              confirmed = null
              confirmedRev = 0
              pending = []
              buffered = []
              opened = null
              set({ ...noProject(), historyWaiting: false, ...(get().dir !== null ? LEFT_PROJECT : {}) })
              continue
            }
            // Edits on their way were made to the project that was left: a copy of it has the same ids, and would take them.
            if (get().dir !== null && fresh.dir !== get().dir) {
              pending = []
              held = null
              opening = null
            }
            confirmed = { project: fresh.project, sequences: fresh.sequences }
            opened = opening?.id ?? fresh.openSequence ?? null
            confirmedRev = fresh.rev
            // A save that ended during the fetch is newer than what the snapshot says of it.
            const heard = heardSave as Extract<CoreEvent, { type: 'save' }> | null
            savedRev = Math.max(fresh.savedRev ?? fresh.rev, heard?.rev ?? 0)
            set({ saveProblem: heard ? heard.problem : (fresh.saveProblem ?? null) })
            for (const p of pending) if (p.rev === null && p !== held?.batch) p.maybeIn = true
            // Events that arrived during the fetch: older ones are in the snapshot, newer ones continue it in order.
            const events = buffered.sort((x, y) => x.rev - y.rev)
            buffered = []
            let gap = false
            for (const e of events) {
              if (consume(e) === 'gap') {
                gap = true
                break
              }
            }
            // Another project (or none): the guides, the control editor and the Generate form held its asset ids.
            set({ dir: fresh.dir, ...(fresh.dir !== get().dir ? { historyWaiting: true, ...LEFT_PROJECT } : {}) })
            rebase(true)
            if (gap) syncAgain = true
          }
        } finally {
          syncing = null
        }
      })()
      idle = Promise.all([idle, syncing.catch(() => undefined)]).then(() => undefined)
      return syncing
    }
    /** Edits on their way to the core. */
    const sending = new Set<Promise<void>>()
    /** Sends a batch that is in `pending` and shown. */
    const send = (batch: Pending, name?: string): Promise<void> => {
      const p = post(batch, name).finally(() => sending.delete(p))
      sending.add(p)
      return p
    }
    const post = async (batch: Pending, name?: string): Promise<void> => {
      set({ saving: true })
      try {
        const res = await api.post<{ rev?: number }>('/api/ops', { actor: HUMAN, clientBatchId: batch.id, ops: batch.ops, ...(name ? { description: name } : {}) })
        // Accepted. It stays shown until its echo (or a snapshot) confirms it; a reply rev <= confirmedRev means it already is.
        if (typeof res?.rev === 'number') {
          batch.rev = res.rev
          if (pending.includes(batch) && batch.rev <= confirmedRev) rebase(true)
        }
      } catch (e) {
        pending = pending.filter((p) => p !== batch)
        if (e instanceof ApiError && e.status === 409 && e.error.code === 'AgentWorking') {
          // An agent started meanwhile: its bar shows who.
          rebase()
          set(agentRefused())
          await track(api.get<AgentWork>('/api/agent-work').then((w) => set({ agentWork: w?.editing ? { ...w, heardAt: Date.now() } : NO_AGENT_WORK })))
          return
        }
        if (e instanceof ApiError && e.status === 409) {
          rebase()
          set(editRefused(e.error))
          return
        }
        // Taken back at once: when nothing answers, reading the project again fails too.
        rebase()
        const m = MESSAGES[get().lang]
        set({ toast: m.store.editFailed(plainError(e, m)), toastAbout: null })
        await track(resync())
      } finally {
        if (!pending.some((p) => p.rev === null && p !== held?.batch)) set({ saving: false, unsaved: unsaved() })
      }
    }

    const track = (p: Promise<void>): Promise<void> => {
      const q = p.catch(() => undefined)
      idle = Promise.all([idle, q]).then(() => undefined)
      return q
    }

    /** The styles as the core lists them now; null when the read fails (what was there stays). */
    const readStyles = (): Promise<StyleList | null> =>
      api
        .get<unknown>('/api/styles')
        .then(readStyleList)
        .catch(() => null)
    let stylesSeq = 0

    const refreshSide = async () => {
      const seq = ++stylesSeq
      void track(readStyles().then((styles) => void (styles && seq === stylesSeq && set({ styles }))))
      const open = get().dir !== null
      const [jobs, comments, history, agents, chat, control, approvals, offers, agentWork, conversations] = await Promise.all([
        // Each on its own: one that fails does not keep the chat from loading. Comments and history are the project's.
        api.get<{ jobs: Job[] }>('/api/jobs').catch(() => ({ jobs: [] as Job[] })),
        open ? api.get<{ comments: StudioComment[] }>('/api/comments').catch(() => ({ comments: [] as StudioComment[] })) : { comments: [] as StudioComment[] },
        open ? api.get<History>(HISTORY_URL).catch(() => get().history) : get().history,
        api.get<{ agents: AgentInfo[] }>('/api/agents').catch(() => ({ agents: [] as AgentInfo[] })),
        api.get<Chat>('/api/chat').catch(() => EMPTY_CHAT),
        api.get<Control>('/api/control').catch(() => NO_CONTROL),
        api.get<{ approvals: ModelApproval[] }>('/api/models/approvals').catch(() => ({ approvals: [] })),
        api.get<{ offers: VfxOffer[] }>('/api/vfx/offers').catch(() => ({ offers: [] })),
        api.get<AgentWork>('/api/agent-work').catch(() => NO_AGENT_WORK),
        api.get<Conversations>('/api/chat/conversations').catch(() => NO_CONVERSATIONS),
      ])
      set({
        jobs: jobs.jobs,
        comments: comments.comments,
        history,
        historyWaiting: false,
        agents: agents.agents,
        chat: chat?.status ? chat : EMPTY_CHAT,
        control: control?.owner ? control : NO_CONTROL,
        modelApprovals: approvals?.approvals ?? [],
        vfxOffers: offers?.offers ?? [],
        agentWork: agentWork?.editing ? { ...agentWork, heardAt: Date.now() } : NO_AGENT_WORK,
        conversations: conversations?.conversations ? conversations : NO_CONVERSATIONS,
      })
    }

    return {
      range: null,
      loop: false,
      playing: false,
      project: null,
      dir: null,
      historyWaiting: false,
      sequences: new Map(),
      currentSequence: null,
      playhead: 0,
      selection: [],
      cuts: [],
      tool: 'select',
      snapping: keptSwitch('snapping'),
      linking: keptSwitch('linking'),
      closeGaps: keptSwitch('closeGaps'),
      clipboard: null,
      clipboardAt: 0,
      jobs: [],
      hiddenRefusals: [],
      comments: [],
      history: { entries: [], runs: [] },
      agents: [],
      modelApprovals: [],
      vfxPick: null,
      vfxTarget: null,
      vfxShow: null,
      vfxOffers: [],
      guides: {},
      generateForm: { chosen: null, values: {}, picked: {} },
      generateFocus: 0,
      generateRan: null,
      recipeView: null,
      againAsk: null,
      looks: null,
      saveLook: null,
      techniqueForm: NO_TECHNIQUE_FORM,
      techniques: null,
      styles: null,
      saveTechnique: null,
      saveStyle: false,
      controlEdit: null,
      playLockHint: 0,
      toast: null,
      toastAbout: null,
      tab: 'media',
      saving: false,
      unsaved: false,
      saveProblem: null,
      agentOpen: false,
      agentDraft: null,
      handedRequest: null,
      agentSettings: null,
      chatUnread: false,
      chatStopped: false,
      conversations: NO_CONVERSATIONS,
      confirm: null,
      licenceCheck: null,
      update: { kind: 'off' },
      updateLater: false,
      updateAsked: false,
      whatsNew: null,
      pathPrompt: null,
      newProjectOpen: false,
      saveCopyOf: null,
      renderOpen: false,
      theme: loadThemePref(),
      resolvedTheme: 'dark',
      language: loadLangPref(),
      lang: 'en',
      chat: EMPTY_CHAT,
      control: NO_CONTROL,
      agentWork: NO_AGENT_WORK,
      sceneVersions: {},
      effectVersions: {},
      developer: null,
      recording: null,
      recorderAvailable: false,

      async loadDeveloper() {
        try {
          const d = await api.get<{ developerMode: boolean; version: string; sourceDir: string | null }>('/api/dev/info')
          set({ developer: { on: !!d?.developerMode, version: d?.version ?? '', sourceDir: d?.sourceDir ?? null } })
        } catch {
          /* an older core: no developer mode */
        }
      },

      async load() {
        // With or without a project (Record shows on the welcome screen too); `recording` events keep it current.
        // A `recording` event that comes while it is read is newer than its answer: the answer is then dropped.
        const seen = recordingEvents
        void track(
          api.get<{ recording?: unknown; recorder?: unknown }>('/api/recordings/current').then((r) => {
            if (recordingEvents === seen) set({ recording: viewOf(r?.recording), recorderAvailable: r?.recorder === true })
          }),
        )
        await resync()
        await refreshSide()
      },

      async applyLocal(ops, name) {
        if (!confirmed || ops.length === 0) return
        void get().sendHeld()
        if (agentBusy(get())) return set(agentRefused())
        // Ids are made once, here: a rebase re-applies the same batch and the core keeps them (live check L3).
        const batch: Pending = { id: newBatchId(), ops: withIds(ops), rev: null, maybeIn: false }
        pending.push(batch)
        rebase()
        if (!pending.includes(batch)) {
          // Does not apply on top of what we know: our view is stale. Show the server's truth.
          await track(resync())
          return
        }
        await send(batch, name)
      },

      refusedNow() {
        const busy = agentBusy(get())
        if (busy) set(agentRefused())
        return busy
      },

      holdLocal(id, make, name) {
        if (held && held.of !== id) void get().sendHeld()
        if (!confirmed) return
        if (agentBusy(get())) return void get().sendHeld()
        const was = held?.batch
        pending = pending.filter((p) => p !== was)
        const ops = make(replay(confirmed, pending).state.sequences, was !== undefined)
        const batch: Pending = { id: was?.id ?? newBatchId(), ops: withIds(ops), rev: null, maybeIn: false }
        held = { of: id, batch, name }
        if (ops.length) pending.push(batch)
        rebase()
      },

      async sendHeld() {
        const { batch, name } = held ?? {}
        held = null
        if (batch && pending.includes(batch)) {
          if (agentBusy(get())) {
            pending = pending.filter((p) => p !== batch)
            rebase()
            set(agentRefused())
          } else void send(batch, name)
        }
        await Promise.all(sending)
      },

      handleEvent(e) {
        switch (e.type) {
          case 'ops': {
            if (syncing) {
              buffered.push(e) // also during the very first load, when `confirmed` is still null
              return
            }
            if (!confirmed) return
            if (consume(e) === 'gap') void resync().catch(() => undefined)
            else rebase()
            return
          }
          case 'project':
            // Another window opened or created a project: its state, then its jobs, comments and history (as a load).
            void track(resync().then(() => refreshSide()))
            return
          case 'save': {
            heardSave = e
            if (!confirmed || syncing) return
            const again = get().saveProblem !== null && !e.problem
            savedRev = Math.max(savedRev, e.rev)
            set({ saveProblem: e.problem, unsaved: unsaved(), ...(again ? { toast: MESSAGES[get().lang].saves.again, toastAbout: null } : {}) })
            return
          }
          case 'job': {
            const jobs = get().jobs
            const at = jobs.findIndex((j) => j.id === e.job.id)
            // Said once, when it ends.
            const gone = e.job.state === 'done' && jobs[at]?.state !== 'done' ? takenOff(e.job.result, MESSAGES[get().lang]) : null
            set({ jobs: at >= 0 ? jobs.map((j, k) => (k === at ? e.job : j)) : [...jobs, e.job], ...(gone ? { toast: gone, toastAbout: null } : {}) })
            return
          }
          case 'agents':
            set({ agents: e.agents })
            return
          case 'model_approvals':
            set({ modelApprovals: e.approvals })
            return
          case 'vfx_offers':
            set({ vfxOffers: e.offers })
            return
          case 'pending_edits':
            return // for connected agents; the studio shows comment status instead
          case 'comments':
            void track(readOfProject<{ comments: StudioComment[] }>('/api/comments', (r) => set({ comments: r.comments })))
            return
          case 'history':
            if (e.entries || e.runs) set({ history: mergeHistory(get().history, e.entries ?? [], e.runs ?? []) })
            else void track(readOfProject<History>(HISTORY_URL, (history) => set({ history })))
            return
          case 'chat': {
            const before = get().chat
            const chat = applyChat(before, e)
            const replies = (c: Chat) => c.entries.filter((x) => x.role === 'agent').length
            const begins = chat.status.state === 'working' && before.status.state !== 'working'
            set({ chat, ...(begins ? { chatStopped: false } : {}), ...(!get().agentOpen && replies(chat) > replies(before) ? { chatUnread: true } : {}) })
            return
          }
          case 'chat_conversations': {
            const changed = e.current !== get().conversations.current
            set({ conversations: { current: e.current, conversations: e.conversations } })
            // Another conversation is open: its transcript replaces the window's.
            if (changed) void track(api.get<Chat>('/api/chat').then((chat) => set({ chat: chat?.status ? chat : EMPTY_CHAT })))
            return
          }
          case 'control':
            set({ control: { owner: e.owner, request: e.request } })
            return
          case 'scene':
          {
            // A file inside a folder scene (scenes/x/main.js) changes that scene (scenes/x) too.
            const versions = { ...get().sceneVersions, [e.src]: e.version }
            const parts = e.src.split('/')
            for (let i = 2; i < parts.length; i++) versions[parts.slice(0, i).join('/')] = e.version
            set({ sceneVersions: versions })
            return
          }
          case 'account':
            // Connected: what was refused for want of the account is not the answer any more.
            if (accountUsable(e.account as { connected?: boolean; invalid?: boolean; expired?: boolean } | null)) {
              const stale = get()
                .jobs.filter((j) => j.state === 'failed' && j.errorCode && ACCOUNT_REFUSALS.includes(j.errorCode))
                .map((j) => j.id)
              set({ hiddenRefusals: [...new Set([...get().hiddenRefusals, ...stale])] })
            }
            window.dispatchEvent(new CustomEvent(ACCOUNT_EVENT, { detail: e }))
            return
          case 'recording': {
            recordingEvents++
            const before = get().recording
            const view = viewOf(e.recording)
            set({ recording: view, recorderAvailable: e.recorder === true })
            // Saved while its project was not open: kept there, and added when that project opens (said once).
            const waits = (view?.result as { waitingFor?: unknown; waitingForName?: unknown } | null)?.waitingFor
            if (view?.phase === 'done' && typeof waits === 'string' && !(before?.id === view.id && before.phase === 'done')) {
              const named = (view.result as { waitingForName?: unknown }).waitingForName
              const name = typeof named === 'string' && named ? named : folderName(waits)
              set({ toast: MESSAGES[get().lang].record.keptInProject(name), toastAbout: { open: { dir: waits } } })
            }
            return
          }
          case 'recording_added':
            set({ toast: MESSAGES[get().lang].record.added(e.projectName || folderName(e.project)), toastAbout: null })
            return
          case 'recorder_command':
            return // the recorder window's; the studio follows the `recording` events
          case 'looks':
            // A look was saved, renamed or removed (an agent, Settings, another window): whoever shows them reads again.
            window.dispatchEvent(new Event(LOOKS_EVENT))
            return
          case 'techniques':
            // A technique was saved, renamed or removed (an agent, Settings, another window): read again.
            window.dispatchEvent(new Event(TECHNIQUES_EVENT))
            return
          case 'effects':
            // An effect page was written or copied in, an effect kept or removed: whoever lists them reads again.
            window.dispatchEvent(new Event(EFFECTS_EVENT))
            return
          case 'effect': {
            // A preview running the effect reloads it once for a burst of its files (the watcher tells each file).
            const effect = effectOfFile(e.path)
            if (!effect) return
            if (Object.keys(effectChanges).length === 0) effectChangesDir = get().dir
            else if (effectChangesDir !== get().dir) {
              effectChanges = {}
              effectChangesDir = get().dir
            }
            effectChanges[effect] = e.version
            effectTimer ??= setTimeout(() => {
              effectTimer = null
              const changes = effectChanges
              effectChanges = {}
              // Another project opened meanwhile: these were its effects.
              if (effectChangesDir !== get().dir) return
              set({ effectVersions: { ...get().effectVersions, ...changes } })
            }, EFFECT_COALESCE_MS)
            return
          }
          case 'styles': {
            // Saved, edited, renamed, imported or removed (anyone): read again; whoever shows the styles follows the
            // store. An agent's change is told in a toast naming the style the event names (`style`, `what`), with
            // its name and version from this read; without an id (an older core), or a failed read, the general line.
            const actor = e.actor?.kind === 'agent' ? e.actor : null
            const seq = ++stylesSeq
            void track(
              readStyles().then((styles) => {
                if (styles && seq === stylesSeq) set({ styles })
                if (!actor) return
                const news = styleNews(e.style, e.what, styles)
                const m = MESSAGES[get().lang]
                const who = agentName(actor.name, m)
                get().showToast(styleToast(who, news, m), { style: { id: 'id' in news ? news.id : null } })
              }),
            )
            return
          }
          case 'recent':
            window.dispatchEvent(new CustomEvent(RECENT_EVENT))
            return
          case 'timeline':
            if (opening) opening.heard.push(e.sequence)
            else follow(e.sequence)
            return
          case 'agent_work':
            set({ agentWork: { editing: e.editing, stopped: e.stopped, heardAt: Date.now() } })
            return
        }
      },

      refreshSide: () => track(refreshSide()),
      resync: () => track(resync()),
      whenIdle: () => idle,
      // The control editor shows one still picture: while it is open nothing moves the playhead (the timeline, the
      // transport, an edit request's row); the refusal is said next to the transport.
      // Nor while a voice is recorded: it is said to what plays (the viewer moves it, voice/useVoiceTake.ts).
      setPlayhead: (playhead) => (voiceTake(get()) ? undefined : get().controlEdit ? set({ playLockHint: Date.now() }) : set({ playhead: Math.max(0, Math.round(playhead)) })),
      setSelection: (selection) => set({ selection, cuts: [] }),
      setCuts: (cuts) => set({ cuts, selection: [] }),
      setTool: (tool) => set({ tool }),
      toggleEdit: (what) => {
        const on = !get()[what]
        keepSwitch(what, on)
        set({ [what]: on } as Pick<StudioState, EditSwitch>)
      },
      showSequence: open,
      setCurrentSequence: (currentSequence, told) => {
        if (voiceTake(get())) return
        opened = currentSequence
        open(currentSequence)
        if (!told) return
        const mine = (opening = { id: currentSequence, heard: opening?.heard ?? [] })
        void told.then((answer) => {
          if (opening !== mine) return
          opening = null
          // Somebody else opened one after it.
          const last = mine.heard.at(-1)
          if (last !== undefined && last !== mine.id && (answer === null || mine.heard.includes(mine.id))) follow(last)
        })
      },
      setTab: (tab) => set({ tab }),
      setAgentOpen: (agentOpen) => set({ agentOpen, ...(agentOpen ? { chatUnread: false } : {}) }),
      toggleAgent: () => get().setAgentOpen(!get().agentOpen),
      askAgent: (agentDraft) => {
        set({ agentDraft })
        get().setAgentOpen(true)
      },
      loadAgentSettings: () => api.get<AgentSettings>('/api/settings').then((agentSettings) => set({ agentSettings })),
      saveAgentSettings: async (patch) => {
        try {
          set({ agentSettings: await api.put<AgentSettings>('/api/settings', patch) })
          return true
        } catch (e) {
          get().showToast(plainError(e, MESSAGES[get().lang]))
          return false
        }
      },
      setPathPrompt: (pathPrompt) => set({ pathPrompt }),
      setNewProjectOpen: (newProjectOpen) => set({ newProjectOpen }),
      setSaveCopyOf: (saveCopyOf) => set({ saveCopyOf }),
      setRenderOpen: (renderOpen) => set({ renderOpen }),
      setTheme: (theme) => {
        saveThemePref(theme)
        set({ theme })
      },
      setLanguage: (language) => {
        saveLangPref(language)
        set({ language })
      },
      dismissToast: () => set({ toast: null, toastAbout: null }),
      showToast: (toast, about) => set({ toast, toastAbout: about ?? null }),
    }
  })
  // The range and the playhead are the timeline's they were set on: another one (or another project) shows its own. What
  // was chosen, and a play that runs, end with the timeline they were on.
  const ranges = new Map<string, TimelineRange | null>()
  const playheads = new Map<string, number>()
  const shown = (s: StudioState) => `${s.project?.id ?? ''}|${s.currentSequence ?? ''}`
  store.subscribe((s, prev) => {
    if (shown(s) === shown(prev)) return
    ranges.set(shown(prev), prev.range)
    if (s.range === prev.range) store.setState({ range: ranges.get(shown(s)) ?? null })
    if (!s.project || s.project.id !== prev.project?.id) return
    playheads.set(shown(prev), prev.playhead)
    store.setState({ selection: [], cuts: [], vfxPick: null, playing: false, ...(s.playhead === prev.playhead ? { playhead: playheads.get(shown(s)) ?? 0 } : {}) })
  })
  store.subscribe((s, prev) => {
    if (!s.toastAbout) return
    // Another toast in its place (set without a subject): the subject was the old one's.
    if (s.toast !== prev.toast && s.toastAbout === prev.toastAbout) return store.setState({ toastAbout: null })
    if (s.toast && s.toast === prev.toast && s.toastAbout === prev.toastAbout && toastGone(s.toastAbout, s, prev)) store.setState({ toast: null, toastAbout: null })
  })
  return store
}

export const useStudio = createStudioStore(realApi)
