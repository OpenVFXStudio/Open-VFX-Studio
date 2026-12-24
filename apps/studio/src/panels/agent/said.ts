// What the core itself writes into the chat, in the person's language. It comes in English, as a sentence: a conversation
// keeps its lines as they were written, and one that is opened again may be from an older OVS. What the agent, its maker or
// the computer says is not in here and stays as it is. `test/chat-said.test.tsx` holds each sentence against the core's.
import { isProgramName } from '../../chat'
import type { Messages } from '../../i18n'

/** `who`: the agent the sentence names. `found`: the rest of what stands in it. */
type Say = (m: Messages, who: string, ...found: string[]) => string

/** Written in the person's own place when the comments on the video are sent as they are. */
const EDITS = /^Make my (?<a>\d+) pending edits? \(review comments?\)\.$/
const SAYS: [RegExp, Say][] = [
  [/^(?<who>.+) can't continue this conversation's memory, so it starts again with the conversation as text\.$/, (m, who) => m.chatNotes.memory(who)],
  [EDITS, (m, _, n) => m.chatNotes.edits(Number(n))],
  [/^Included your (?<a>\d+) comments? from the preview\.$/, (m, _, n) => m.chatNotes.included(Number(n))],
  [/^To sign in, open (?<a>\S+) and enter the code (?<b>.+)\.$/, (m, _, page, code) => m.chatNotes.code(page, code)],
  [/^Sign in on the page that opened in your browser\.$/, (m) => m.chatNotes.opened],
  [/^To sign in, open (?<a>\S+)$/, (m, _, page) => m.chatNotes.open(page)],
  [/^(?<who>.+) (stopped|stopped with an error|answered with an error)\.$/, (m, who) => m.chat.agentStopped(who)],
  [/^(?<who>.+) did not get ready\.$/, (m, who) => m.chatNotes.notReady(who)],
  [/^(?<who>.+) did not start a conversation\.$/, (m, who) => m.chatNotes.noConversation(who)],
  [/^Could not start the sign-in: (?<a>[^]+)$/, (m, _, why) => m.chatNotes.signInNotStarted(why)],
  [/^Could not start (?<who>[^:]+): (?<a>[^]+)$/, (m, who, why) => m.chatNotes.notStarted(who, why)],
  [/^The sign-in was stopped\.$/, (m) => m.chatNotes.signInStopped],
  [/^The sign-in did not finish\.$/, (m) => m.chatNotes.signInUnfinished],
  [/^Save your API key to sign in with it\.$/, (m) => m.chatNotes.saveKey],
  [/^The other agent has no start command yet\.$/, (m) => m.chatNotes.noCommand],
]

/** `text` as the core wrote it, said in the language of `m`. `agent`: what the chat calls the agent, for a sentence that
 *  names none. */
export function chatSaid(text: string, m: Messages, agent: string): string {
  for (const [sentence, say] of SAYS) {
    const g = sentence.exec(text)
    const { who, a, b } = g?.groups ?? {}
    // Only of an agent: the same words about something else are not the core's.
    if (!g || (who && who !== agent && who !== 'The agent' && !isProgramName(who))) continue
    return say(m, !who || who === 'The agent' ? agent : who, ...[a, b].filter((x) => x !== undefined))
  }
  return text
}

/** What stands as the person's message: their own words, but for the one line the core writes for them. */
export const askedSaid = (text: string, m: Messages): string => (EDITS.test(text) ? chatSaid(text, m, '') : text)
