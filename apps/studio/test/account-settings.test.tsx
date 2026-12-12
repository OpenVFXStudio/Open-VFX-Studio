// Settings › Accounts: connect Hugging Face by sign-in or token, and the answers a gated download gives.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { ProjectBar } from '../src/panels/Layout'
import { ModelStore } from '../src/panels/ModelStore'
import { JobsPanel } from '../src/panels/JobsPanel'
import { useStudio } from '../src/store'

type Call = { method: string; url: string; body: any }
let calls: Call[]
let account: any
let putReply: { status: number; body: any }
let open: ReturnType<typeof vi.fn>
let installReply: { status: number; body: any } | null
let checkReply: { status: number; body: any } | null

const OFF = { connected: false, name: null, gatedRead: null, via: null, expired: false, invalid: false }
const ON = { connected: true, name: 'mira', gatedRead: true, via: 'token', expired: false, invalid: false }
const WAITING = 'Finish signing in with your browser…'
const TOKEN_PAGE = 'https://huggingface.co/settings/tokens/new?tokenType=fineGrained&canReadGatedRepos=true&tokenName=Open%20VFX%20Studio'

beforeEach(() => {
  localStorage.clear()
  calls = []
  account = OFF
  putReply = { status: 200, body: ON }
  installReply = null
  checkReply = null
  open = vi.fn()
  vi.stubGlobal('open', open)
  vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
    const method = init?.method ?? 'GET'
    const body = init?.body ? JSON.parse(String(init.body)) : undefined
    calls.push({ method, url: String(url), body })
    const json = (v: unknown, status = 200) => new Response(JSON.stringify(v), { status })
    const u = String(url)
    if (u === '/api/accounts/huggingface/sign-in') return json({ url: 'https://huggingface.co/oauth/authorize?x=1' })
    if (u === '/api/accounts/huggingface/check') {
      if (checkReply?.status === 200) account = checkReply.body
      return checkReply ? json(checkReply.body, checkReply.status) : json(account)
    }
    if (u === '/api/accounts/huggingface' && method === 'GET') return json(account)
    if (u === '/api/accounts/huggingface' && method === 'PUT') {
      if (putReply.status === 200) account = putReply.body
      return json(putReply.body, putReply.status)
    }
    if (u === '/api/accounts/huggingface' && method === 'DELETE') {
      account = OFF
      return json({})
    }
    if (u.startsWith('/api/models/store'))
      return json({
        cards: [
          {
            id: 'flux', name: 'FLUX', summary: '', source: 'verified', kind: 'image', capabilities: [], runner: null, repo: null, sizeGb: 20, vramGb: 12, license: null, commercial: null, downloads: null, remoteCode: false,
            verdict: { status: 'installable', reasons: { gpu: { needGb: 12, haveGb: 24, name: 'x', fit: 'fits' }, ramGb: 32, disk: { needGb: 20, freeGb: 100, enough: true }, platform: 'w', platformStatus: 'works', runner: null, gated: true, license: null, commercial: null, verified: true, remoteCode: false } },
          },
        ],
      })
    if (method === 'POST' && u.endsWith('/install') && installReply) return json(installReply.body, installReply.status)
    return json({ projects: [] })
  })
  useStudio.setState({ lang: 'en', language: 'en', jobs: [], hiddenRefusals: [], project: null })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ language: 'system', lang: 'en', jobs: [] })
})

const openAccounts = async () => {
  render(<ProjectBar />)
  fireEvent.click(screen.getByRole('menuitem', { name: 'File' }))
  fireEvent.click(screen.getByRole('menuitem', { name: /Settings/ }))
  fireEvent.click(await screen.findByRole('tab', { name: 'Accounts' }))
}
const accountEvent = (signIn: string, acc: any, error?: any) =>
  act(() => useStudio.getState().handleEvent({ type: 'account', provider: 'huggingface', signIn, account: acc, ...(error ? { error } : {}) } as any))

describe('Settings › Accounts', () => {
  it('sign_in_opens_the_browser_and_waits', async () => {
    await openAccounts()
    fireEvent.click(await screen.findByRole('button', { name: 'Sign in with Hugging Face' }))
    await screen.findByText(WAITING)
    expect(open).toHaveBeenCalledWith('https://huggingface.co/oauth/authorize?x=1', '_blank', 'noopener,noreferrer')
    expect(calls.some((c) => c.method === 'POST' && c.url === '/api/accounts/huggingface/sign-in')).toBe(true)
    expect(screen.getByRole('button', { name: 'Cancel' })).toBeTruthy()
    await accountEvent('connected', { ...ON, via: 'signIn' })
    expect(await screen.findByText('mira')).toBeTruthy()
    expect(screen.queryByText(WAITING)).toBeNull()
  })

  it('cancelling the wait goes back to the sign-in button', async () => {
    await openAccounts()
    fireEvent.click(await screen.findByRole('button', { name: 'Sign in with Hugging Face' }))
    fireEvent.click(await screen.findByRole('button', { name: 'Cancel' }))
    expect(await screen.findByRole('button', { name: 'Sign in with Hugging Face' })).toBeTruthy()
  })

  it('a failed sign-in says why', async () => {
    await openAccounts()
    fireEvent.click(await screen.findByRole('button', { name: 'Sign in with Hugging Face' }))
    await screen.findByText(WAITING)
    await accountEvent('timedOut', OFF, { code: 'SignInTimedOut', message: 'core english' })
    expect(await screen.findByText('Signing in was not finished within 5 minutes. Try again.')).toBeTruthy()
    expect(screen.queryByText(WAITING)).toBeNull()
  })

  it('an_expired_sign_in_says_sign_in_again', async () => {
    account = { ...OFF, expired: true, via: 'signIn' }
    await openAccounts()
    expect(await screen.findByText('Signed out (expired). Sign in again.')).toBeTruthy()
  })

  it('connects_and_shows_the_name', async () => {
    await openAccounts()
    fireEvent.click(await screen.findByRole('button', { name: 'Use a token instead' }))
    fireEvent.change(screen.getByLabelText('Paste your token'), { target: { value: 'hf_abc' } })
    fireEvent.click(screen.getByRole('button', { name: 'Connect' }))
    expect(await screen.findByText('mira')).toBeTruthy()
    expect(calls.find((c) => c.method === 'PUT')?.body).toEqual({ token: 'hf_abc' })
    expect(screen.queryByDisplayValue('hf_abc')).toBeNull()
  })

  it('shows_why_a_token_was_refused', async () => {
    const cases: [number, string, string][] = [
      [400, 'InvalidToken', 'That token was not accepted. Check that you copied all of it.'],
      [502, 'HubUnreachable', 'Hugging Face could not be reached. Try again in a moment.'],
      [500, 'Keychain', 'Could not save your Hugging Face account in Windows Credential Manager. Try again; if it keeps failing, connect again.'],
    ]
    for (const [status, code, line] of cases) {
      putReply = { status, body: { error: { code, message: 'core words' } } }
      await openAccounts()
      fireEvent.click(await screen.findByRole('button', { name: 'Use a token instead' }))
      fireEvent.change(screen.getByLabelText('Paste your token'), { target: { value: 'hf_bad' } })
      fireEvent.click(screen.getByRole('button', { name: 'Connect' }))
      expect(await screen.findByText(line)).toBeTruthy()
      cleanup()
    }
  })

  it('warns_when_the_token_cannot_read_gated_models', async () => {
    account = { ...ON, gatedRead: false }
    await openAccounts()
    expect(await screen.findByText("This token cannot download gated models. Create one with 'Read access to public gated repositories'.")).toBeTruthy()
  })

  it('disconnects', async () => {
    account = ON
    await openAccounts()
    fireEvent.click(await screen.findByRole('button', { name: 'Disconnect' }))
    expect(await screen.findByRole('button', { name: 'Sign in with Hugging Face' })).toBeTruthy()
    expect(calls.some((c) => c.method === 'DELETE' && c.url === '/api/accounts/huggingface')).toBe(true)
  })

  it('create_a_token_opens_the_prefilled_page', async () => {
    await openAccounts()
    fireEvent.click(await screen.findByRole('button', { name: 'Use a token instead' }))
    fireEvent.click(screen.getByRole('button', { name: 'Create a token' }))
    expect(open).toHaveBeenCalledWith(TOKEN_PAGE, '_blank', 'noopener,noreferrer')
  })

  it('shows Korean words', async () => {
    useStudio.setState({ lang: 'ko', language: 'ko' })
    render(<ProjectBar />)
    fireEvent.click(screen.getByRole('menuitem', { name: '파일' }))
    fireEvent.click(screen.getByRole('menuitem', { name: /설정/ }))
    fireEvent.click(await screen.findByRole('tab', { name: '계정' }))
    expect(await screen.findByRole('button', { name: '허깅페이스로 로그인' })).toBeTruthy()
  })
})

describe('the Hugging Face card', () => {
  it('the section says what accounts are for and where the sign-in is kept', async () => {
    await openAccounts()
    expect(await screen.findByRole('heading', { name: 'Accounts' })).toBeTruthy()
    expect(screen.getByText('Connect services OVS downloads models from. Your sign-in stays in Windows Credential Manager.')).toBeTruthy()
    expect(screen.getByText('Needed for models you must accept terms for, like FLUX.')).toBeTruthy()
  })

  it('sign-in tells the core the studio language, for the page the browser shows', async () => {
    await openAccounts()
    fireEvent.click(await screen.findByRole('button', { name: 'Sign in with Hugging Face' }))
    await screen.findByText(WAITING)
    expect(calls.find((c) => c.url === '/api/accounts/huggingface/sign-in')?.body).toEqual({ lang: 'en' })
    cleanup()
    calls = []
    useStudio.setState({ lang: 'ko', language: 'ko' })
    render(<ProjectBar />)
    fireEvent.click(screen.getByRole('menuitem', { name: '파일' }))
    fireEvent.click(screen.getByRole('menuitem', { name: /설정/ }))
    fireEvent.click(await screen.findByRole('tab', { name: '계정' }))
    fireEvent.click(await screen.findByRole('button', { name: '허깅페이스로 로그인' }))
    await screen.findByText('브라우저에서 로그인을 마쳐 주세요…')
    expect(calls.find((c) => c.url === '/api/accounts/huggingface/sign-in')?.body).toEqual({ lang: 'ko' })
  })

  it('a badge says the state', async () => {
    const cases: [any, string][] = [
      [OFF, 'Not connected'],
      [ON, 'Connected'],
      [{ ...ON, invalid: true }, 'Needs attention'],
      [{ ...ON, gatedRead: false }, 'Needs attention'],
      [{ ...OFF, expired: true, via: 'signIn' }, 'Needs attention'],
    ]
    for (const [acc, badge] of cases) {
      account = acc
      await openAccounts()
      expect((await screen.findByTestId('account-badge')).textContent).toBe(badge)
      cleanup()
    }
  })

  it('connected says how and what it can do', async () => {
    account = { ...ON, via: 'signIn' }
    await openAccounts()
    expect(await screen.findByText('Signed in through your browser · Can download gated models')).toBeTruthy()
    cleanup()
    account = ON
    await openAccounts()
    expect(await screen.findByText('Connected with a token · Can download gated models')).toBeTruthy()
  })

  it('a sign-in that cannot read gated models says so and offers Sign in again', async () => {
    account = { ...ON, via: 'signIn', gatedRead: false }
    await openAccounts()
    expect(await screen.findByText('This sign-in cannot download gated models')).toBeTruthy()
    expect(screen.queryByText(/Can download gated models/)).toBeNull()
    fireEvent.click(screen.getByRole('button', { name: 'Sign in again' }))
    await screen.findByText(WAITING)
  })

  it('Check asks Hugging Face again and shows what it found', async () => {
    account = ON
    await openAccounts()
    checkReply = { status: 200, body: { ...ON, gatedRead: false } }
    fireEvent.click(await screen.findByRole('button', { name: 'Check' }))
    expect(await screen.findByText("This token cannot download gated models. Create one with 'Read access to public gated repositories'.")).toBeTruthy()
    expect(calls.some((c) => c.method === 'POST' && c.url === '/api/accounts/huggingface/check')).toBe(true)
    checkReply = { status: 502, body: { error: { code: 'HubUnreachable', message: 'core words' } } }
    fireEvent.click(screen.getByRole('button', { name: 'Check' }))
    expect(await screen.findByText('Hugging Face could not be reached. Try again in a moment.')).toBeTruthy()
  })
})

describe('missed events and invalid accounts', () => {
  const startWaiting = async () => {
    await openAccounts()
    fireEvent.click(await screen.findByRole('button', { name: 'Sign in with Hugging Face' }))
    await screen.findByText(WAITING)
  }
  it('a focus with a connected account ends the wait without an event', async () => {
    await startWaiting()
    account = { ...ON, via: 'signIn' }
    act(() => {
      window.dispatchEvent(new Event('focus'))
    })
    expect(await screen.findByText('mira')).toBeTruthy()
    expect(screen.queryByText(WAITING)).toBeNull()
  })

  it('cancel looks at the account again', async () => {
    await startWaiting()
    account = { ...ON, via: 'signIn' }
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    expect(await screen.findByText('mira')).toBeTruthy()
  })

  it('the wait ends when the time has passed with no event', async () => {
    await openAccounts()
    const signIn = await screen.findByRole('button', { name: 'Sign in with Hugging Face' })
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    try {
      fireEvent.click(signIn)
      for (let i = 0; i < 20; i++) await act(async () => { await new Promise<void>((r) => queueMicrotask(r)) })
      await act(async () => {
        await vi.advanceTimersByTimeAsync(0)
      })
      expect(screen.queryByText(WAITING)).toBeTruthy()
      await act(async () => {
        await vi.advanceTimersByTimeAsync(5 * 60_000 + 11_000)
      })
      for (let i = 0; i < 20; i++) await act(async () => { await new Promise<void>((r) => queueMicrotask(r)) })
      expect(screen.queryByText(WAITING)).toBeNull()
    } finally {
      vi.useRealTimers()
    }
  })

  it('a late stale read does not overwrite a fresh event', async () => {
    let release: () => void = () => {}
    const gate = new Promise<void>((r) => (release = r))
    const real = globalThis.fetch
    let first = true
    vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
      if (first && String(url) === '/api/accounts/huggingface' && (init?.method ?? 'GET') === 'GET') {
        first = false
        await gate
        return new Response(JSON.stringify(OFF), { status: 200 })
      }
      return real(url, init)
    })
    await openAccounts()
    await accountEvent('connected', { ...ON, via: 'signIn' })
    expect(await screen.findByText('mira')).toBeTruthy()
    release()
    await new Promise((r) => setTimeout(r, 20))
    expect(screen.getByText('mira')).toBeTruthy()
  })

  it('an invalid sign-in offers Sign in again', async () => {
    account = { ...ON, via: 'signIn', invalid: true }
    await openAccounts()
    expect(await screen.findByText('Hugging Face no longer accepts this sign-in.')).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Sign in again' }))
    await screen.findByText(WAITING)
  })

  it('an invalid token offers a new token', async () => {
    account = { ...ON, via: 'token', invalid: true }
    await openAccounts()
    expect(await screen.findByText('Hugging Face no longer accepts this token.')).toBeTruthy()
    expect(screen.queryByRole('button', { name: 'Sign in again' })).toBeNull()
    fireEvent.click(screen.getByRole('button', { name: 'Paste a new token' }))
    fireEvent.change(screen.getByLabelText('Paste your token'), { target: { value: 'hf_new' } })
    putReply = { status: 200, body: ON }
    fireEvent.click(screen.getByRole('button', { name: 'Connect' }))
    await waitFor(() => expect(calls.find((c) => c.method === 'PUT')?.body).toEqual({ token: 'hf_new' }))
  })

  it('an unknown sign-in error shows a generic line, not the core words', async () => {
    await startWaiting()
    await accountEvent('failed', OFF, { code: 'Strange', message: 'core english' })
    expect(await screen.findByText('Signing in did not work. Try again.')).toBeTruthy()
    expect(screen.queryByText('core english')).toBeNull()
  })

  it('a connected account without a name says Connected', async () => {
    account = { ...ON, name: null }
    await openAccounts()
    expect(await screen.findByText('Connected')).toBeTruthy()
  })
})

const FLUX_PAGE = 'https://huggingface.co/black-forest-labs/FLUX.1-dev'
const NEEDS_ACCOUNT_EN = "FLUX needs your Hugging Face account. Connect it in Settings › Accounts, accept the model's terms on its page, then try again."
/** An `account` event that is not a sign-in's end (a token saved, a disconnect, a check). */
const accountChanged = (acc: any) => act(() => useStudio.getState().handleEvent({ type: 'account', provider: 'huggingface', account: acc } as any))
const failedJob = (id: string, errorCode?: string, error = 'core words') => ({
  id, kind: 'install-model', label: `Install ${id}`, subject: 'FLUX', state: 'failed', progress: 0, etaSec: null, error, result: null, log: [], ...(errorCode ? { errorCode, errorUrl: FLUX_PAGE } : {}),
})

describe('gated answers', () => {
  it('a_needs_account_install_error_offers_settings', async () => {
    installReply = { status: 409, body: { error: { code: 'NeedsAccount', message: 'core words', url: FLUX_PAGE, settings: 'accounts' } } }
    render(
      <>
        <ProjectBar />
        <ModelStore onClose={() => {}} />
      </>,
    )
    fireEvent.click(await screen.findByRole('button', { name: 'Install' }))
    expect(await screen.findByText(NEEDS_ACCOUNT_EN)).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Open Settings › Accounts' }))
    expect(await screen.findByRole('tab', { name: 'Accounts', selected: true })).toBeTruthy()
  })

  it('an_accept_terms_error_offers_the_page', async () => {
    installReply = { status: 409, body: { error: { code: 'AcceptTerms', message: 'core words', url: FLUX_PAGE } } }
    render(<ModelStore onClose={() => {}} />)
    fireEvent.click(await screen.findByRole('button', { name: 'Install' }))
    await screen.findByText("Accept FLUX's terms on its Hugging Face page with your account, then try again.")
    fireEvent.click(screen.getByRole('button', { name: 'Open the model page' }))
    expect(open).toHaveBeenCalledWith(FLUX_PAGE, '_blank', 'noopener,noreferrer')
  })

  it('a refusal is said in Korean with the model name', async () => {
    useStudio.setState({ lang: 'ko', language: 'ko' })
    installReply = { status: 409, body: { error: { code: 'NeedsAccount', message: 'core words', url: FLUX_PAGE, settings: 'accounts' } } }
    render(<ModelStore onClose={() => {}} />)
    fireEvent.click(await screen.findByRole('button', { name: '설치' }))
    const line = await screen.findByText(/FLUX.*허깅페이스 계정/)
    expect(line.textContent).not.toContain('core words')
    expect(screen.getByRole('button', { name: '설정 › 계정 열기' })).toBeTruthy()
  })

  it('a token that cannot read gated models says so and offers settings', async () => {
    installReply = { status: 409, body: { error: { code: 'NoGatedAccess', message: 'core words', settings: 'accounts' } } }
    render(<ModelStore onClose={() => {}} />)
    fireEvent.click(await screen.findByRole('button', { name: 'Install' }))
    await screen.findByText(/Your Hugging Face token cannot download gated models\./)
    expect(screen.getByRole('button', { name: 'Open Settings › Accounts' })).toBeTruthy()
  })

  it('a connection that no longer works says connect again (no page to open)', async () => {
    useStudio.setState({ jobs: [{ ...failedJob('j1'), errorCode: 'NeedsAccount', errorSettings: 'accounts' }] })
    render(<JobsPanel />)
    await screen.findByText('Your Hugging Face connection no longer works. Connect it again in Settings › Accounts.')
    expect(screen.getByRole('button', { name: 'Open Settings › Accounts' })).toBeTruthy()
  })

  it('a failed renewal is said in the user language, in the jobs list and as a toast', async () => {
    useStudio.setState({ lang: 'ko', language: 'ko', jobs: [{ ...failedJob('j1'), errorCode: 'RenewFailed', error: 'core words' }] })
    const { unmount } = render(<JobsPanel />)
    const line = await screen.findByText(/허깅페이스 로그인을 갱신하지 못했어요/)
    expect(line.textContent).not.toContain('core words')
    unmount()
    installReply = { status: 502, body: { error: { code: 'RenewFailed', message: 'core words' } } }
    render(<ModelStore onClose={() => {}} />)
    fireEvent.click(await screen.findByRole('button', { name: '설치' }))
    await waitFor(() => expect(useStudio.getState().toast).toMatch(/허깅페이스 로그인을 갱신하지 못했어요/))
  })

  it('a keychain refusal is said in the user language', async () => {
    useStudio.setState({ lang: 'ko', language: 'ko', jobs: [{ ...failedJob('j1'), errorCode: 'Keychain', error: 'core words' }] })
    render(<JobsPanel />)
    const line = await screen.findByText(/자격 증명 관리자/)
    expect(line.textContent).not.toContain('core words')
    useStudio.setState({ lang: 'en', language: 'en' })
    await screen.findByText(/Windows Credential Manager/)
  })

  it('a keychain refusal is a toast in the user language, with no core words', async () => {
    installReply = { status: 500, body: { error: { code: 'Keychain', message: 'core words' } } }
    useStudio.setState({ lang: 'ko', language: 'ko' })
    render(<ModelStore onClose={() => {}} />)
    fireEvent.click(await screen.findByRole('button', { name: '설치' }))
    await waitFor(() => expect(useStudio.getState().toast).toMatch(/자격 증명 관리자/))
    expect(useStudio.getState().toast).not.toContain('core words')
  })

  it('connecting clears a refusal shown on the card', async () => {
    installReply = { status: 409, body: { error: { code: 'NeedsAccount', message: 'core words', url: FLUX_PAGE } } }
    render(<ModelStore onClose={() => {}} />)
    fireEvent.click(await screen.findByRole('button', { name: 'Install' }))
    await screen.findByText(NEEDS_ACCOUNT_EN)
    await accountEvent('connected', ON)
    await waitFor(() => expect(screen.queryByText(NEEDS_ACCOUNT_EN)).toBeNull())
  })

  it('the store judges its cards again whenever the account changes', async () => {
    render(<ModelStore onClose={() => {}} />)
    await screen.findByRole('button', { name: 'Install' })
    const reads = () => calls.filter((c) => c.url.startsWith('/api/models/store')).length
    const before = reads()
    // A token saved (no sign-in): the cards are read again, so a gated one stops saying it needs an account.
    await accountChanged(ON)
    await waitFor(() => expect(reads()).toBe(before + 1))
    // Disconnected: read again too.
    await accountChanged(OFF)
    await waitFor(() => expect(reads()).toBe(before + 2))
  })

  it('a failed install job offers the same step in the Jobs panel', async () => {
    useStudio.setState({
      jobs: [{ id: 'j1', kind: 'install-model', label: 'Install FLUX (x)', state: 'failed', progress: 0, etaSec: null, error: 'Accept the terms of FLUX first.', result: null, log: [], errorCode: 'AcceptTerms', errorUrl: 'https://huggingface.co/x/y' }],
    })
    render(<JobsPanel />)
    fireEvent.click(await screen.findByRole('button', { name: 'Open the model page' }))
    await waitFor(() => expect(open).toHaveBeenCalledWith('https://huggingface.co/x/y', '_blank', 'noopener,noreferrer'))
  })

  it('connecting hides the refused jobs in the Jobs panel', async () => {
    useStudio.setState({ jobs: [failedJob('needs', 'NeedsAccount'), failedJob('terms', 'AcceptTerms'), failedJob('other', undefined, 'disk full')] })
    render(<JobsPanel />)
    expect(screen.getAllByTestId('job-row')).toHaveLength(3)
    // Disconnecting changes nothing about them.
    await accountChanged(OFF)
    expect(screen.getAllByTestId('job-row')).toHaveLength(3)
    await accountChanged(ON)
    await waitFor(() => expect(screen.getAllByTestId('job-row')).toHaveLength(1))
    expect(screen.getByText('disk full')).toBeTruthy()
  })

  it('a revoked or expired token does not clear what was refused', async () => {
    installReply = { status: 409, body: { error: { code: 'NeedsAccount', message: 'core words', url: FLUX_PAGE } } }
    useStudio.setState({ jobs: [failedJob('needs', 'NeedsAccount')] })
    render(
      <>
        <ModelStore onClose={() => {}} />
        <JobsPanel />
      </>,
    )
    fireEvent.click(await screen.findByRole('button', { name: 'Install' }))
    await screen.findAllByText(NEEDS_ACCOUNT_EN)
    // A check found the token revoked: still connected on paper, but not usable.
    await accountChanged({ ...ON, connected: true, invalid: true })
    await accountChanged({ ...ON, connected: true, expired: true })
    expect(useStudio.getState().hiddenRefusals).toEqual([])
    expect(screen.getAllByText(NEEDS_ACCOUNT_EN).length).toBeGreaterThan(0)
    // A good one clears both.
    await accountChanged({ ...ON, connected: true, invalid: false, expired: false })
    await waitFor(() => expect(screen.queryByText(NEEDS_ACCOUNT_EN)).toBeNull())
    expect(useStudio.getState().hiddenRefusals).toEqual(['needs'])
  })

  it('Check waits while a browser sign-in is being waited for', async () => {
    account = { ...ON, via: 'signIn', invalid: true }
    await openAccounts()
    fireEvent.click(await screen.findByRole('button', { name: 'Sign in again' }))
    await screen.findByText(WAITING)
    expect((screen.getByRole('button', { name: 'Check' }) as HTMLButtonElement).disabled).toBe(true)
  })

  it('an account change that is not a sign-in does not end a sign-in being waited for', async () => {
    await openAccounts()
    fireEvent.click(await screen.findByRole('button', { name: 'Sign in with Hugging Face' }))
    await screen.findByText(WAITING)
    await accountChanged(OFF)
    expect(screen.getByText(WAITING)).toBeTruthy()
  })
})
