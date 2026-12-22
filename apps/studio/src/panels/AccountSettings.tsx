// Settings › Accounts: connect Hugging Face, by signing in in the browser or with a pasted token. One card per
// service: its logo, a status badge, then what to do (sign in, wait for the browser, or who is connected and Check).
// A gated model (FLUX) downloads only for a connected account that accepted its terms. Also the one-line answer a
// refused download gives (`Refusal`), with the step that fixes it.
import { useCallback, useEffect, useRef, useState } from 'react'
import { api, ApiError } from '../api'
import { known, plainError } from '../errors'
import { useT } from '../i18n'
import { ACCOUNT_EVENT, useStudio } from '../store'
// Hugging Face's logo, unmodified, from their brand assets (https://huggingface.co/brand):
// https://huggingface.co/datasets/huggingface/brand-assets/resolve/main/hf-logo.svg. Used only to mean "connect to
// Hugging Face" (their OAuth docs, "Branding": "You are free to use your own design for the button").
import hfLogo from '../hf-logo.svg'
import { openSettings } from './SettingsDialog'
import { Skeleton, Sweep } from '../ui/Skeleton'
import { Reason } from '../ui/Reason'

type Account = { connected: boolean; name: string | null; gatedRead: boolean | null; via: 'token' | 'signIn' | null; expired: boolean; invalid: boolean }
/** `signIn` only when a sign-in ended; without it the account changed some other way (a token, a disconnect, a check). */
type AccountEvent = { provider: string; signIn?: string; account: Account; error?: { code: string; message: string } }

const PATH = '/api/accounts/huggingface'
/** Hugging Face's token page with a fine-grained token that may read gated repositories, already named. */
export const TOKEN_PAGE = 'https://huggingface.co/settings/tokens/new?tokenType=fineGrained&canReadGatedRepos=true&tokenName=Open%20VFX%20Studio'
// The desktop shell sends http(s) links to the system browser.
const openPage = (url: string) => window.open(url, '_blank', 'noopener,noreferrer')

/** A sign-in the core gives up on after 5 minutes; the studio checks once just after. */
const SIGN_IN_WAIT_MS = 5 * 60_000 + 10_000

export function AccountSettings() {
  const t = useT()
  const m = t.accounts
  const lang = useStudio((st) => st.lang)
  const [account, setAccount] = useState<Account | null>(null)
  // The first read came back (or failed): until then the card shows no state and no actions, only their shapes.
  const [read, setRead] = useState(false)
  const [waiting, setWaiting] = useState(false)
  const [tokenForm, setTokenForm] = useState(false)
  const [token, setToken] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  // Bumped by every event and every request start: a GET that finds it changed is stale and is dropped.
  const stamp = useRef(0)

  const words = useCallback((e: unknown): string => {
    const code = e instanceof ApiError ? e.error.code : ''
    return Object.hasOwn(m.errors, code) ? m.errors[code as keyof typeof m.errors] : plainError(e, t)
  }, [m, t])

  /** Reads the account again; `stop` ends the waiting whatever it finds (cancelled, or the sign-in timed out). */
  const sync = useCallback(
    async (stop: boolean) => {
      const mine = ++stamp.current
      try {
        const a = await api.get<Account>(PATH)
        if (stamp.current !== mine) return
        setAccount(a)
        if (stop || a.connected) setWaiting(false)
      } catch (e) {
        if (stamp.current === mine && stop) setWaiting(false)
        if (stamp.current === mine && !stop) setError(words(e))
      } finally {
        setRead(true)
      }
    },
    [words],
  )

  useEffect(() => {
    void sync(false)
  }, [sync])
  // The sign-in ends in the browser; the core tells the studio when.
  useEffect(() => {
    const on = (ev: Event) => {
      const d = (ev as CustomEvent<AccountEvent>).detail
      if (d.provider !== 'huggingface') return
      stamp.current++
      setAccount(d.account)
      setRead(true)
      // Not a sign-in's end: a sign-in being waited for goes on.
      if (d.signIn === undefined) return
      setWaiting(false)
      setError(d.error ? (Object.hasOwn(m.signInErrors, d.error.code) ? m.signInErrors[d.error.code as keyof typeof m.signInErrors] : m.signInFailed) : null)
    }
    window.addEventListener(ACCOUNT_EVENT, on)
    return () => window.removeEventListener(ACCOUNT_EVENT, on)
  }, [m])
  // An event can be missed (the window slept, the socket dropped): look again when the user comes back from the
  // browser, and once after the core's own 5 minutes.
  useEffect(() => {
    if (!waiting) return
    const back = () => {
      if (document.visibilityState !== 'hidden') void sync(false)
    }
    window.addEventListener('focus', back)
    document.addEventListener('visibilitychange', back)
    const t = setTimeout(() => void sync(true), SIGN_IN_WAIT_MS)
    return () => {
      window.removeEventListener('focus', back)
      document.removeEventListener('visibilitychange', back)
      clearTimeout(t)
    }
  }, [waiting, sync])

  const signIn = async () => {
    setError(null)
    try {
      // The page the browser shows at the end speaks the studio's language.
      const r = await api.post<{ url: string }>(`${PATH}/sign-in`, { lang })
      setWaiting(true)
      openPage(r.url)
    } catch (e) {
      setError(words(e))
    }
  }
  const connect = async () => {
    setError(null)
    setBusy(true)
    try {
      stamp.current++
      setAccount(await api.put<Account>(PATH, { token: token.trim() }))
      setToken('')
      setTokenForm(false)
    } catch (e) {
      setError(words(e))
    } finally {
      setBusy(false)
    }
  }
  /** Asks Hugging Face now (renews an expired sign-in first) and shows what it found. */
  const check = async () => {
    setError(null)
    setBusy(true)
    try {
      stamp.current++
      setAccount(await api.post<Account>(`${PATH}/check`))
    } catch (e) {
      setError(words(e))
    } finally {
      setBusy(false)
    }
  }
  const disconnect = async () => {
    setError(null)
    try {
      await api.delete(PATH)
      setWaiting(false)
      await sync(true)
    } catch (e) {
      setError(words(e))
    }
  }

  const tokenFields = (
    <div className="account-token">
      <button type="button" onClick={() => openPage(TOKEN_PAGE)}>
        {m.createToken}
      </button>
      <input type="password" autoComplete="off" spellCheck={false} aria-label={m.pasteToken} placeholder={m.pasteToken} value={token} onChange={(e) => setToken(e.target.value)} />
      <button type="button" disabled={busy || !token.trim()} onClick={() => void connect()}>
        {m.connect}
      </button>
    </div>
  )
  const waitingRow = (
    <div className="account-wait">
      <span role="status">{m.waiting}</span>
      <button type="button" onClick={() => void sync(true)}>
        {m.cancel}
      </button>
      {/* Work in progress in the browser: the light sweeps along under the line (DESIGN.md §9). */}
      <Sweep className="account-sweep" />
    </div>
  )
  const warn = (text: string) => (
    <p className="account-warn" role="status">
      {text}
    </p>
  )

  const via = account?.via === 'signIn' ? 'signIn' : 'token'
  const noGated = !!account?.connected && !account.invalid && account.gatedRead === false
  /** Something the user must fix: the matching step is offered (Sign in again, or Paste a new token). */
  const needsFix = !!account?.connected && (account.invalid || noGated)
  const tone = account && (account.invalid || account.expired || noGated) ? 'attention' : account?.connected ? 'connected' : 'off'

  return (
    <section className="accounts" aria-label={m.section}>
      <div className="account-card">
        <div className="account-head">
          <span className="account-logo" aria-hidden="true">
            <img src={hfLogo} alt="" draggable={false} />
          </span>
          <h4>{m.huggingface}</h4>
          {read ? (
            <span className={`account-badge ${tone} loaded`} data-testid="account-badge">
              <i aria-hidden="true" />
              {m.badge[tone]}
            </span>
          ) : (
            // Not read yet: a neutral badge's shape, not "Not connected".
            <span className="account-badge waiting sweep" aria-hidden="true" />
          )}
        </div>
        {!read ? (
          <Skeleton kind="lines" count={2} className="account-skel" label={t.loading.account} />
        ) : account?.connected ? (
          <>
            <div className="account-who">
              {account.name && (
                <span className="account-avatar" aria-hidden="true">
                  {account.name.slice(0, 1).toUpperCase()}
                </span>
              )}
              <div>
                {account.name && <div className="account-name">{account.name}</div>}
                <div className="account-line">{m.connectedLine(via, !account.invalid && account.gatedRead)}</div>
              </div>
            </div>
            {account.invalid && warn(via === 'signIn' ? m.invalidSignIn : m.invalidToken)}
            {noGated && warn(via === 'signIn' ? m.noGatedSignIn : m.noGated)}
            <div className="account-actions">
              {needsFix &&
                (via === 'signIn' ? (
                  <button type="button" className="primary" disabled={waiting} onClick={() => void signIn()}>
                    {m.signInAgain}
                  </button>
                ) : (
                  !tokenForm && (
                    <button type="button" className="primary" onClick={() => setTokenForm(true)}>
                      {m.pasteNewToken}
                    </button>
                  )
                ))}
              <button type="button" disabled={busy || waiting} onClick={() => void check()}>
                {m.check}
              </button>
              <button type="button" className="quiet" onClick={() => void disconnect()}>
                {m.disconnect}
              </button>
            </div>
            {waiting && waitingRow}
            {needsFix && via === 'token' && tokenForm && tokenFields}
          </>
        ) : (
          <>
            <p className="account-why">{m.why}</p>
            {account?.expired && warn(m.expired)}
            {account?.invalid && !account.expired && warn(account.via === 'token' ? m.invalidToken : m.invalidSignIn)}
            {waiting ? (
              waitingRow
            ) : (
              <div className="account-actions">
                <button type="button" className="primary hf-sign-in" onClick={() => void signIn()}>
                  <img src={hfLogo} alt="" draggable={false} />
                  {m.signIn}
                </button>
                {!tokenForm && (
                  <button type="button" className="link" onClick={() => setTokenForm(true)}>
                    {m.useToken}
                  </button>
                )}
              </div>
            )}
            {tokenForm && !waiting && tokenFields}
          </>
        )}
        {error && (
          <p className="account-error" role="alert">
            <Reason said={error} />
          </p>
        )}
      </div>
    </section>
  )
}

const HF_PAGE = 'https://huggingface.co/'

/** The answer to a download Hugging Face refused, in the user's language, with the step that fixes it: connect
 *  (Settings › Accounts), connect again (`NeedsAccount` without a page: the stored token stopped working), a token
 *  that can read gated models (`NoGatedAccess`), or accept the model's terms on its page. `name`: the model (else
 *  the repository from `url`); an unknown code shows the core's own `message`.
 *  Also what this computer lacks for a job (`NoEncoder`, `MissingTool`; errors.ts). */
export function Refusal({ code, message, url, name }: { code?: string; message: string; url?: string; name?: string }) {
  const all = useT()
  const m = all.accounts
  const model = name || (url?.startsWith(HF_PAGE) ? url.slice(HF_PAGE.length) : undefined)
  const text =
    code === 'NeedsAccount'
      ? url
        ? model
          ? m.refusal.needsAccount(model)
          : message
        : m.refusal.reconnect
      : code === 'AcceptTerms' && model
        ? m.refusal.acceptTerms(model)
        : code === 'NoGatedAccess'
          ? m.refusal.noGatedAccess
          : code === 'RenewFailed'
            ? m.refusal.renewFailed
            : code === 'Keychain'
              ? m.refusal.keychain
              : (known({ code: code ?? '', message }, all) ?? message)
  return (
    <>
      <span className="note error">{text}</span>
      {(code === 'NeedsAccount' || code === 'NoGatedAccess') && (
        <button type="button" onClick={() => openSettings('accounts')}>
          {m.openAccounts}
        </button>
      )}
      {code === 'AcceptTerms' && url && (
        <button type="button" onClick={() => openPage(url)}>
          {m.openModelPage}
        </button>
      )}
      {code === 'NoEncoder' && url && (
        <button type="button" onClick={() => openPage(url)}>
          {all.errors.openMicrosoft}
        </button>
      )}
    </>
  )
}
