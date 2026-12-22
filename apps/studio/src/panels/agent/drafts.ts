// What is written to the agent and not begun yet, kept outside the window that shows it: the window closes, turns to the
// list or to another conversation, and what was typed is there again. Each conversation has its own. Over a restart
// they are among the small settings (kept.ts), as far as those have room: 4096 characters for all of them, the newest
// first.
import { create } from 'zustand'
import type { ChatStatus } from '../../chat'
import { readKept, writeKept } from '../../kept'
import { useStudio, type StudioState } from '../../store'

const KEPT = 'ovs.agent.drafts'
const ROOM = 4096
const WRITE_MS = 400

/** A conversation: of a project (or of the welcome screen), and which. A new one has no id until its first message. */
const keyOf = (s: Pick<StudioState, 'dir' | 'conversations'>): string => `${s.dir ?? ''}\n${s.conversations.current ?? ''}`

/** A message sent that the agent has not begun: the status and the transcript's length then, and its conversation. */
type Sent = { text: string; status: ChatStatus; from: number; key: string }

function read(): Record<string, string> {
  try {
    const list = JSON.parse(readKept(KEPT) || '[]') as unknown
    return Array.isArray(list) ? Object.fromEntries(list.filter((x): x is [string, string] => Array.isArray(x) && x.length === 2 && x.every((v) => typeof v === 'string'))) : {}
  } catch {
    return {}
  }
}
/** Per conversation, the one written last at the end. */
const useDrafts = create<{ texts: Record<string, string> }>(() => ({ texts: read() }))
let sent: Sent[] = []

let timer: ReturnType<typeof setTimeout> | undefined
function write(): void {
  clearTimeout(timer)
  timer = undefined
  let out: string[] = []
  for (const entry of Object.entries(useDrafts.getState().texts).reverse()) {
    const next = [JSON.stringify(entry), ...out]
    if (next.join().length + 2 <= ROOM) out = next
  }
  writeKept(KEPT, `[${out.join()}]`)
}
if (typeof window !== 'undefined') window.addEventListener('beforeunload', () => timer !== undefined && write())

function put(key: string, change: (typed: string) => string): void {
  const { [key]: was = '', ...texts } = useDrafts.getState().texts
  const now = change(was)
  if (now === was) return
  useDrafts.setState({ texts: now ? { ...texts, [key]: now } : texts })
  timer ??= setTimeout(write, WRITE_MS)
}

const joined = (above: string, typed: string) => [above, typed].filter((l) => l.trim()).join('\n')
/** Messages that will not be begun go back into the box, above what was typed meanwhile: sending again is one key. */
function giveBack(back: Sent[]): void {
  sent = sent.filter((w) => !back.includes(w))
  for (const key of new Set(back.map((w) => w.key))) put(key, (typed) => joined(back.filter((w) => w.key === key).map((w) => w.text).join('\n'), typed))
}

/** The conversation `from` goes on as `to`. */
function carry(from: string, to: string): void {
  const text = useDrafts.getState().texts[from] ?? ''
  put(from, () => '')
  put(to, (there) => joined(there, text))
  for (const w of sent) if (w.key === from) w.key = to
}

const begun = (w: Sent, s: StudioState) => s.chat.entries.slice(w.from).some((e) => e.role === 'user' && e.text === w.text)

/** The project changed, and the list of conversations is still the last one's. */
let listBehind = false
useStudio.subscribe((s, was) => {
  if (s.chat === was.chat && s.conversations === was.conversations && s.dir === was.dir) return
  const [from, to] = [keyOf(was), keyOf(s)]
  // Taken up before the change, by the transcript it stands in.
  sent = sent.filter((w) => !begun(w, was) && (w.key !== to || !begun(w, s)))
  if (from !== to) {
    const id = s.conversations.current
    // The same talk under another name: a new one that got its id with its first message, or the welcome screen's that a
    // project takes over.
    const [old, list] = [was.conversations.conversations, s.conversations.conversations].map((l) => l.map((c) => c.id))
    const named = s.dir === was.dir && was.conversations.current === null && id !== null && !old!.includes(id) && old!.every((c) => list!.includes(c))
    if (named || listBehind || (was.dir === null && s.dir !== null)) carry(from, to)
    // Another one is shown: what it left waiting is not begun any more.
    else giveBack(sent.filter((w) => w.key === from))
  }
  if (s.dir !== was.dir) listBehind = s.conversations === was.conversations
  else if (s.conversations !== was.conversations) listBehind = false
  // The agent failed: the core lets go of what waited.
  if (s.chat.status.state === 'error') giveBack(sent.filter((w) => w.key === to && w.status !== s.chat.status))
})

/** The open conversation's draft, and what changes it. */
export function useDraft(): [string, (change: string | ((typed: string) => string)) => void] {
  const key = useStudio(keyOf)
  const text = useDrafts((d) => d.texts[key] ?? '')
  return [text, (change) => put(keyOf(useStudio.getState()), typeof change === 'string' ? () => change : change)]
}

/** The draft goes out: it leaves the box at once, and comes back if `post` or the agent fails before it is begun. */
export async function sendDraft(post: (text: string) => Promise<unknown>): Promise<void> {
  const s = useStudio.getState()
  const key = keyOf(s)
  const text = (useDrafts.getState().texts[key] ?? '').trim()
  if (!text) return
  const mine: Sent = { text, status: s.chat.status, from: s.chat.entries.length, key }
  sent.push(mine)
  put(key, () => '')
  try {
    await post(text)
  } catch (e) {
    if (sent.includes(mine)) giveBack([mine])
    throw e
  }
}

/** For tests: as when OVS starts (`forget`: for the first time). */
export function readDraftsAgain(forget = false): void {
  if (forget) writeKept(KEPT, '')
  else if (timer !== undefined) write()
  clearTimeout(timer)
  timer = undefined
  sent = []
  listBehind = false
  useDrafts.setState({ texts: read() })
}
