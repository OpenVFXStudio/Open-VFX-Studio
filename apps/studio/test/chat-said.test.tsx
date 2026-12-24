// What the core writes into the chat itself (not what the agent says) shows in the person's language.
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import type { ChatEntry, ChatStatus } from '../src/chat'
import { MESSAGES } from '../src/i18n/prefs'
import { chatSaid } from '../src/panels/agent/said'
import { ChatPanel } from '../src/panels/ChatPanel'
import { useStudio } from '../src/store'

const core = ['agent_link/session.rs', 'agent_link/claude.rs', 'agent_link/codex.rs', 'agent_link/acp.rs', 'chat/mod.rs']
  .map((f) => readFileSync(join(__dirname, '../../../crates/ovs-core/src', f), 'utf8'))
  .join('\n')

/** The sentence as it stands in the core, one as it arrives, and what must stand in every translation. */
const SENTENCES: [string, string, string[]][] = [
  ["{label} can't continue this conversation's memory, so it starts again with the conversation as text.", "Claude Code can't continue this conversation's memory, so it starts again with the conversation as text.", ['Claude Code']],
  ['Included your {open} comment{s} from the preview.', 'Included your 1 comment from the preview.', ['1']],
  ['Included your {open} comment{s} from the preview.', 'Included your 12 comments from the preview.', ['12']],
  ['Make my {n} pending edit{} (review comment{}).', 'Make my 1 pending edit (review comment).', ['1']],
  ['Make my {n} pending edit{} (review comment{}).', 'Make my 12 pending edits (review comments).', ['12']],
  ['To sign in, open {page} and enter the code {code}.', 'To sign in, open https://a.example/device and enter the code AB-12.', ['https://a.example/device', 'AB-12']],
  ['Sign in on the page that opened in your browser.', 'Sign in on the page that opened in your browser.', []],
  ['To sign in, open {url}', 'To sign in, open https://a.example/x?y=1', ['https://a.example/x?y=1']],
  ['The agent stopped.', 'The agent stopped.', ['Codex']],
  ['Codex stopped with an error.', 'Codex stopped with an error.', ['Codex']],
  ['Claude Code stopped with an error.', 'Claude Code stopped with an error.', ['Claude Code']],
  ['The agent answered with an error.', 'The agent answered with an error.', ['Codex']],
  ['{label} did not get ready.', 'Codex did not get ready.', ['Codex']],
  ['Codex did not start a conversation.', 'Codex did not start a conversation.', ['Codex']],
  ['The agent did not start a conversation.', 'The agent did not start a conversation.', ['Codex']],
  ['Could not start {label}: {e}', 'Could not start Codex: no such file', ['Codex', 'no such file']],
  ['Save your API key to sign in with it.', 'Save your API key to sign in with it.', ['API']],
  ['The other agent has no start command yet.', 'The other agent has no start command yet.', []],
  ['The sign-in was stopped.', 'The sign-in was stopped.', []],
  ['The sign-in did not finish.', 'The sign-in did not finish.', []],
  ['Could not start the sign-in: {e}', 'Could not start the sign-in: no such file', ['no such file']],
]

const status = (o: Partial<ChatStatus> = {}): ChatStatus => ({ state: 'ready', agent: 'Claude Code', authMethods: [], error: null, queued: 0, ...o })
const entry = (o: Partial<ChatEntry>): ChatEntry => ({ id: 'e1', role: 'agent', text: '', tool: null, permission: null, at: '', ...o })

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ lang: 'en' })
})

describe('what the core says in the chat', () => {
  it.each(SENTENCES)('%s', (inCore, arrives, keeps) => {
    // The core changed its sentence: change the pattern in panels/agent/said.ts with it.
    expect(core).toContain(inCore)
    const said = Object.entries(MESSAGES).map(([lang, m]) => [lang, chatSaid(arrives, m, 'Codex')] as const)
    expect(said).toHaveLength(9)
    for (const [lang, text] of said) {
      for (const k of keeps) expect(text, lang).toContain(k)
      if (lang !== 'en') expect(text, lang).not.toBe(arrives)
    }
    // Simplified and traditional Chinese may say a short one alike.
    expect(new Set(said.map(([, text]) => text)).size).toBeGreaterThanOrEqual(8)
  })

  it('what the agent or its maker says stays as it is', () => {
    const own = "You've hit your usage limit. Try again at 5 PM."
    expect(chatSaid(own, MESSAGES.ko, 'Codex')).toBe(own)
    expect(chatSaid('The build stopped.', MESSAGES.ko, 'Codex')).toBe('The build stopped.')
  })

  it('names the agent the sentence is about, also in an older conversation and for one with its own start command', () => {
    expect(chatSaid(SENTENCES[0]![1], MESSAGES.ko, 'Codex')).toContain('Claude Code')
    expect(chatSaid('my-agent did not get ready.', MESSAGES.ko, 'my-agent')).toBe(MESSAGES.ko.chatNotes.notReady('my-agent'))
  })

  it('a notice, why the agent stopped and why signing in failed all show in the language', () => {
    vi.stubGlobal('fetch', async () => new Response('{}', { status: 200 }))
    const show = (s: ChatStatus, entries: ChatEntry[] = []) => {
      cleanup()
      useStudio.setState({ lang: 'ko', comments: [], chat: { status: s, entries } })
      return render(<ChatPanel />).container
    }
    const notice = show(status(), [entry({ role: 'notice', text: SENTENCES[0]![1] })]).querySelector('.msg-notice')!
    expect(notice.textContent).toBe(chatSaid(SENTENCES[0]![1], MESSAGES.ko, 'Claude Code'))
    expect(notice.textContent).toMatch(/[가-힣]/)
    const asked = show(status(), [entry({ role: 'user', text: 'Make my 2 pending edits (review comments).' }), entry({ id: 'e2', role: 'user', text: 'Codex stopped.' })])
    expect([...asked.querySelectorAll('.msg-you')].map((e) => e.textContent)).toEqual([MESSAGES.ko.chatNotes.edits(2), 'Codex stopped.'])
    show(status({ state: 'error', error: 'Codex did not get ready.', agent: 'Codex' }))
    expect(screen.getByTestId('chat-error').querySelector('.error-text')!.textContent).toMatch(/^Codex.*[가-힣]/)
    show(status({ state: 'needsSignIn', error: 'The sign-in did not finish.', agent: 'Codex' }))
    expect(screen.getByTestId('chat-sign-in').querySelector('.error-text')!.textContent).toMatch(/[가-힣]/)
  })
})
