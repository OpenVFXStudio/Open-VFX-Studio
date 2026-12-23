//! Sign in with Hugging Face: OAuth 2 authorization code with PKCE (RFC 7636) through a loopback redirect (RFC 8252).
//!
//! `POST /api/accounts/huggingface/sign-in` makes a verifier and a `state`, listens on `127.0.0.1:<free port>` and
//! answers the authorize URL, which the studio opens in the default browser. Hugging Face sends the browser back to
//! `http://127.0.0.1:<port>/callback?code&state` (a registered `http://127.0.0.1/callback` is accepted on any port:
//! <https://huggingface.co/docs/hub/oauth#redirect-uris>). The listener takes one callback with the right `state`,
//! exchanges the code for a token (form POST to the token endpoint; a public app sends only its client ID), names the
//! user with `whoami-v2` (or the OpenID `userinfo`), stores it like a pasted token, answers a page in the studio's
//! language ([`callback_html`]) and closes. It gives up after [`SIGN_IN_TIMEOUT`]. Either way an `account` event tells
//! the studio. One sign-in at a time: a new one replaces the one waiting.
//!
//! The code, the verifier and the tokens are never in a page, an answer, an event or an error message.
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::{JoinHandle, JoinSet};
use tokio_util::sync::CancellationToken;

use super::{CheckError, check_token};
use crate::agent_install::Fetch;
use crate::events::{CoreEvent, EventBus};
use crate::secrets::{
    HfCredential, HfVia, Secrets, hf_entry_lock, hf_forget_unsaved, hf_save, hf_unsaved, keeper,
    now_ms, read_hf_now, write_hf,
};

/// The OVS app registered on Hugging Face (public: no secret).
pub const HF_OAUTH_CLIENT_ID: &str = "7581d88e-c6e3-4445-b226-c2d2989a36e4";
/// What OVS asks for: who the user is, and reading the gated repositories they were granted.
pub const HF_OAUTH_SCOPES: &str = "openid profile gated-repos";
pub const AUTHORIZE_URL: &str = "https://huggingface.co/oauth/authorize";
pub const TOKEN_URL: &str = "https://huggingface.co/oauth/token";
pub const USERINFO_URL: &str = "https://huggingface.co/oauth/userinfo";
/// How long the listener waits for the browser to come back.
pub const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// How long one browser connection may take to send its request head.
const READ_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_HEAD: usize = 16 * 1024;
/// How long to wait after a failed `accept` before the next.
const ACCEPT_RETRY: Duration = Duration::from_millis(100);

/// base64url without padding (RFC 4648 §5).
pub fn base64url(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..=c.len() {
            out.push(char::from(A[((n >> (18 - 6 * i)) & 63) as usize]));
        }
    }
    out
}

fn random_b64url(n: usize) -> io::Result<String> {
    let mut b = vec![0u8; n];
    getrandom::fill(&mut b).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(base64url(&b))
}

/// The PKCE S256 challenge of a verifier.
pub fn challenge(verifier: &str) -> String {
    base64url(&Sha256::digest(verifier.as_bytes()))
}

/// Can a token with this granted scope read gated repositories? `gated-repos`, and the repo scopes that include it.
/// No scope in the token answer means the scope asked for was granted (RFC 6749 §5.1).
pub fn scope_reads_gated(scope: Option<&str>) -> bool {
    scope
        .unwrap_or(HF_OAUTH_SCOPES)
        .split_whitespace()
        .any(|s| {
            matches!(
                s,
                "gated-repos" | "read-repos" | "write-repos" | "manage-repos"
            )
        })
}

const QUERY: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

fn authorize_url(redirect_uri: &str, state: &str, code_challenge: &str) -> String {
    let params = [
        ("response_type", "code"),
        ("client_id", HF_OAUTH_CLIENT_ID),
        ("redirect_uri", redirect_uri),
        ("scope", HF_OAUTH_SCOPES),
        ("state", state),
        ("code_challenge", code_challenge),
        ("code_challenge_method", "S256"),
    ];
    let q: Vec<String> = params
        .iter()
        .map(|(k, v)| format!("{k}={}", percent_encoding::utf8_percent_encode(v, QUERY)))
        .collect();
    format!("{AUTHORIZE_URL}?{}", q.join("&"))
}

/// What the token endpoint answered. No `Debug`: it holds tokens.
pub struct TokenAnswer {
    pub access_token: String,
    /// Seconds.
    pub expires_in: Option<u64>,
    pub refresh_token: Option<String>,
    pub scope: Option<String>,
}

/// Reads a token answer (`access_token`, `token_type`, `expires_in`, `scope`, `id_token`, `refresh_token`).
pub fn parse_token_answer(body: &[u8]) -> Option<TokenAnswer> {
    let v: Value = serde_json::from_slice(body).ok()?;
    let access_token = v["access_token"].as_str().filter(|s| !s.is_empty())?;
    Some(TokenAnswer {
        access_token: access_token.to_string(),
        expires_in: v["expires_in"].as_u64(),
        refresh_token: v["refresh_token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        scope: v["scope"].as_str().map(str::to_string),
    })
}

/// Why the token endpoint gave no token.
#[derive(Debug, PartialEq, Eq)]
pub enum TokenError {
    /// It answered 400 or 401, the statuses RFC 6749 §5.2 refuses a grant or a client with (`invalid_grant`, ...).
    Refused,
    /// No usable answer, or any other status (429, 408, 403, 5xx, ...): try again later.
    Unreachable,
}

fn token_request(fetch: &dyn Fetch, form: &[(&str, &str)]) -> Result<TokenAnswer, TokenError> {
    match fetch.post_form(TOKEN_URL, form) {
        Ok(body) => parse_token_answer(&body).ok_or(TokenError::Unreachable),
        Err(e) => {
            let m = e.to_string();
            if m.starts_with("400 ") || m.starts_with("401 ") {
                Err(TokenError::Refused)
            } else {
                Err(TokenError::Unreachable)
            }
        }
    }
}

/// Why a due renewal did not happen.
#[derive(Debug, PartialEq, Eq)]
pub enum RenewError {
    /// Hugging Face could not be asked now (the refresh token is kept, to try again later).
    Unreachable,
    /// The keychain refused to drop a refused refresh token (or another write that cannot be skipped).
    Keychain(String),
}

impl RenewError {
    /// The error code of the answer (a request's, or a failed job's).
    pub fn code(&self) -> &'static str {
        match self {
            RenewError::Unreachable => RENEW_FAILED_CODE,
            RenewError::Keychain(_) => "Keychain",
        }
    }

    /// What the answer says.
    pub fn message(&self) -> String {
        match self {
            RenewError::Unreachable => RENEW_FAILED.to_string(),
            RenewError::Keychain(e) => format!(
                "Could not save your Hugging Face sign-in in {}: {e}. Try again; if it keeps failing, sign in again.",
                keeper()
            ),
        }
    }
}

/// The credential in use, renewed first if it is due (expired or about to be) and has a refresh token. `Ok(None)`:
/// not connected. The `bool` says whether it is saved in the keychain: a renewed credential the keychain refused is
/// kept in memory for this process (later reads use it, not the stale entry) and each call here retries the write
/// (downloads, gated repository reads, Check); if OVS
/// restarts before it is saved and Hugging Face rotates refresh tokens, the stored refresh token is spent and the
/// user must sign in again. A refused refresh token is dropped (if it is still the stored one), so the answer reads
/// as expired. Takes [`hf_entry_lock`] for the whole of it, so callers at the same time renew once: the second
/// finds the entry renewed. Blocking.
pub fn current(
    secrets: &dyn Secrets,
    fetch: &dyn Fetch,
) -> Result<Option<(HfCredential, bool)>, RenewError> {
    let _entry = hf_entry_lock();
    let Some(mut c) = read_hf_now(secrets) else {
        return Ok(None);
    };
    // Kept in memory only so far: try the keychain again.
    let mut saved = if hf_unsaved(secrets) {
        hf_save(secrets, &c).is_ok()
    } else {
        true
    };
    let Some(sent) = c.refresh_token.clone().filter(|_| c.expired(now_ms())) else {
        return Ok(Some((c, saved)));
    };
    let form = [
        ("grant_type", "refresh_token"),
        ("refresh_token", sent.as_str()),
        ("client_id", HF_OAUTH_CLIENT_ID),
    ];
    match token_request(fetch, &form) {
        Ok(t) => {
            let now = now_ms();
            c.token = t.access_token;
            c.expires_at = t
                .expires_in
                .map(|s| now.saturating_add(s.saturating_mul(1000)));
            if let Some(r) = t.refresh_token {
                c.refresh_token = Some(r);
            }
            if let Some(s) = t.scope.as_deref() {
                c.gated_read = Some(scope_reads_gated(Some(s)));
            }
            c.invalid = false;
            // The renewed token is valid whether or not it could be kept, so a keychain that refuses the write does
            // not fail this download: it is kept in memory for this process and the next call tries the write again.
            saved = match hf_save(secrets, &c) {
                Ok(()) => true,
                Err(e) => {
                    eprintln!("warning: could not save the renewed Hugging Face sign-in: {e}");
                    false
                }
            };
            Ok(Some((c, saved)))
        }
        Err(TokenError::Refused) => {
            // Another OVS process may have renewed it meanwhile: drop only the refresh token that was refused.
            let Some(mut now) = read_hf_now(secrets) else {
                return Ok(None);
            };
            if now.refresh_token.as_deref() == Some(sent.as_str()) {
                now.refresh_token = None;
                hf_save(secrets, &now).map_err(|e| RenewError::Keychain(e.to_string()))?;
            }
            Ok(Some((now, !hf_unsaved(secrets))))
        }
        Err(TokenError::Unreachable) => Err(RenewError::Unreachable),
    }
}

/// The Hugging Face token for a download: the stored one, renewed first if it has expired (or is about to) and can
/// be. `Ok(None)`: no token (not connected, or expired for good). `Err`: a due renewal that could not be done
/// (Hugging Face did not answer, or the keychain refused), which is not "connect again". Blocking.
pub fn fresh_hf_token_result(
    secrets: &dyn Secrets,
    fetch: &dyn Fetch,
) -> Result<Option<String>, RenewError> {
    Ok(current(secrets, fetch)?.and_then(|(c, _)| (!c.expired(now_ms())).then_some(c.token)))
}

/// The error code of a due renewal that could not be done because Hugging Face did not answer.
pub const RENEW_FAILED_CODE: &str = "RenewFailed";

/// What a download or a repository read says when a due renewal could not be done.
pub const RENEW_FAILED: &str = "Could not renew your Hugging Face sign-in (Hugging Face did not answer). Try again in a moment.";

/// The user's name for a new token: `whoami-v2`'s `name`, or `userinfo`'s `preferred_username` when whoami does
/// not answer. `Err` only when Hugging Face refuses the token.
fn name_of(fetch: &dyn Fetch, token: &str) -> Result<Option<String>, CheckError> {
    match check_token(fetch, token) {
        Ok(who) => Ok(who.name),
        Err(CheckError::Invalid) => Err(CheckError::Invalid),
        Err(CheckError::Unreachable(_)) => Ok(fetch
            .get_bearer(USERINFO_URL, token)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v["preferred_username"].as_str().map(str::to_string))),
    }
}

/// Why a sign-in did not connect: `{code, message}` for the studio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInError {
    pub code: &'static str,
    pub message: String,
}

impl SignInError {
    fn refused() -> Self {
        SignInError {
            code: "SignInRefused",
            message: "Hugging Face did not accept the sign-in. Try signing in again.".into(),
        }
    }
    fn unreachable() -> Self {
        SignInError {
            code: "HubUnreachable",
            message: "Could not reach Hugging Face to finish signing in. Check the connection and try again."
                .into(),
        }
    }
    fn denied() -> Self {
        SignInError {
            code: "SignInDenied",
            message: "Signing in was cancelled on Hugging Face.".into(),
        }
    }
    fn timed_out() -> Self {
        SignInError {
            code: "SignInTimedOut",
            message: "Signing in was not finished within 5 minutes. Try again.".into(),
        }
    }
    fn json(&self) -> Value {
        json!({ "code": self.code, "message": self.message })
    }
}

/// Exchanges the code, names the user and stores the account. Blocking.
fn complete(
    secrets: &dyn Secrets,
    fetch: &dyn Fetch,
    code: &str,
    redirect_uri: &str,
    verifier: &str,
) -> Result<(), SignInError> {
    let form = [
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", redirect_uri),
        ("client_id", HF_OAUTH_CLIENT_ID),
        ("code_verifier", verifier),
    ];
    let t = token_request(fetch, &form).map_err(|e| match e {
        TokenError::Refused => SignInError::refused(),
        TokenError::Unreachable => SignInError::unreachable(),
    })?;
    let name = name_of(fetch, &t.access_token).map_err(|_| SignInError::refused())?;
    let now = now_ms();
    let c = HfCredential {
        gated_read: Some(scope_reads_gated(t.scope.as_deref())),
        expires_at: t
            .expires_in
            .map(|s| now.saturating_add(s.saturating_mul(1000))),
        refresh_token: t.refresh_token,
        token: t.access_token,
        via: HfVia::SignIn,
        name,
        invalid: false,
    };
    let _entry = hf_entry_lock();
    write_hf(secrets, &c).map_err(|e| SignInError {
        code: "Keychain",
        message: format!(
            "Could not save your Hugging Face sign-in in {}: {e}",
            keeper()
        ),
    })?;
    hf_forget_unsaved(secrets);
    Ok(())
}

/// What a sign-in needs.
#[derive(Clone)]
pub struct SignInDeps {
    pub secrets: Arc<dyn Secrets>,
    pub fetch: Arc<dyn Fetch>,
    pub bus: EventBus,
    /// The core's shutdown: the listener closes with it.
    pub shutdown: CancellationToken,
    /// The language of the page the browser shows at the end.
    pub lang: PageLang,
    /// Called once a sign-in connected an account, before the event says so (the models forget what another account
    /// read).
    pub connected: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// How a sign-in ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Connected,
    /// The error code.
    Failed(&'static str),
    TimedOut,
    /// The core shut down.
    Stopped,
}

/// A sign-in waiting for the browser.
pub struct Started {
    /// The authorize URL to open.
    pub url: String,
    /// The loopback port listened on.
    pub port: u16,
    pub done: JoinHandle<Outcome>,
}

struct Flow {
    deps: SignInDeps,
    state: String,
    verifier: String,
    redirect_uri: String,
    /// A callback with the right `state` arrived: no other is taken.
    claimed: AtomicBool,
}

/// Starts listening and answers the authorize URL; `done` ends with the sign-in.
pub async fn begin(deps: SignInDeps) -> io::Result<Started> {
    // Loopback only: never 0.0.0.0.
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = listener.local_addr()?.port();
    let verifier = random_b64url(32)?;
    let state = random_b64url(32)?;
    let redirect_uri = format!("http://127.0.0.1:{port}/callback");
    let url = authorize_url(&redirect_uri, &state, &challenge(&verifier));
    let flow = Arc::new(Flow {
        deps,
        state,
        verifier,
        redirect_uri,
        claimed: AtomicBool::new(false),
    });
    let done = tokio::spawn(run(listener, flow));
    Ok(Started { url, port, done })
}

async fn run(listener: TcpListener, flow: Arc<Flow>) -> Outcome {
    let deadline = tokio::time::Instant::now() + SIGN_IN_TIMEOUT;
    let (tx, mut rx) = mpsc::channel::<Result<(), SignInError>>(1);
    // Dropped (aborting every connection) when this task ends or is aborted.
    let mut conns = JoinSet::new();
    let result = loop {
        tokio::select! {
            a = listener.accept() => {
                match a {
                    Ok((s, _)) => {
                        conns.spawn(serve(s, flow.clone(), tx.clone()));
                    }
                    // Out of handles and the like: do not spin on an error that persists.
                    Err(_) => tokio::time::sleep(ACCEPT_RETRY).await,
                }
            }
            Some(r) = rx.recv() => break Some(r),
            () = tokio::time::sleep_until(deadline) => {
                if !flow.claimed.load(Ordering::SeqCst) {
                    break None;
                }
                // The browser came back in time and the exchange is under way: let it finish.
                break Some(
                    tokio::time::timeout(Duration::from_secs(60), rx.recv())
                        .await
                        .ok()
                        .flatten()
                        .unwrap_or_else(|| Err(SignInError::unreachable())),
                );
            }
            () = flow.deps.shutdown.cancelled() => return Outcome::Stopped,
            Some(_) = conns.join_next(), if !conns.is_empty() => {}
        }
    };
    drop(listener);
    drop(conns);
    let secrets = flow.deps.secrets.clone();
    let account = tokio::task::spawn_blocking(move || super::account_state(secrets.as_ref()))
        .await
        .unwrap_or(Value::Null);
    if let (Some(Ok(())), Some(f)) = (&result, &flow.deps.connected) {
        f();
    }
    let (sign_in, error, outcome) = match result {
        Some(Ok(())) => ("connected", None, Outcome::Connected),
        Some(Err(e)) => ("failed", Some(e.json()), Outcome::Failed(e.code)),
        None => (
            "timedOut",
            Some(SignInError::timed_out().json()),
            Outcome::TimedOut,
        ),
    };
    flow.deps.bus.emit(&CoreEvent::Account {
        provider: "huggingface".into(),
        sign_in: Some(sign_in.into()),
        account,
        error,
    });
    outcome
}

/// What that page says, a file for each language OVS has. A further one: its file and its line here (the studio's list is
/// apps/studio/src/i18n/prefs.ts; `every_language_of_the_studio_has_the_page` compares the two).
const PAGE_WORDS: [(&str, &str); 9] = [
    ("en", include_str!("../../assets/signed-in/en.json")),
    ("ko", include_str!("../../assets/signed-in/ko.json")),
    ("ja", include_str!("../../assets/signed-in/ja.json")),
    (
        "zh-Hans",
        include_str!("../../assets/signed-in/zh-Hans.json"),
    ),
    (
        "zh-Hant",
        include_str!("../../assets/signed-in/zh-Hant.json"),
    ),
    ("es", include_str!("../../assets/signed-in/es.json")),
    ("pt-BR", include_str!("../../assets/signed-in/pt-BR.json")),
    ("fr", include_str!("../../assets/signed-in/fr.json")),
    ("de", include_str!("../../assets/signed-in/de.json")),
];

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageWords {
    done: Said,
    failed: Said,
    refused: Said,
    taken: Said,
    not_found: Said,
    /// Beside Hugging Face's logo.
    with: String,
}
#[derive(serde::Deserialize)]
struct Said {
    title: String,
    line: String,
}

/// The language of the page the browser shows after Hugging Face: the studio's, sent with the sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageLang {
    tag: &'static str,
    words: &'static str,
}

impl Default for PageLang {
    fn default() -> Self {
        Self::all()[0]
    }
}

impl PageLang {
    /// Every language there is, English first.
    pub fn all() -> [Self; PAGE_WORDS.len()] {
        PAGE_WORDS.map(|(tag, words)| PageLang { tag, words })
    }
    /// The studio's name of a language (`ko`); English for one there is no page in, and for none.
    pub fn from_tag(tag: Option<&str>) -> Self {
        Self::all()
            .into_iter()
            .find(|l| Some(l.tag) == tag)
            .unwrap_or_default()
    }
    pub fn tag(self) -> &'static str {
        self.tag
    }
    fn words(self) -> PageWords {
        serde_json::from_str(self.words).expect("each file is read by a test")
    }
}

/// What the page the browser shows after Hugging Face says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallbackPage {
    /// Connected.
    Done,
    /// The exchange failed, or the user cancelled on Hugging Face.
    Failed,
    /// Not this sign-in's `state`.
    Refused,
    /// This sign-in's callback came already.
    Taken,
    /// Not `/callback`.
    NotFound,
}

impl CallbackPage {
    /// The title and the one line. Fixed words only: nothing from the request is echoed.
    fn said(self, w: &PageWords) -> &Said {
        match self {
            CallbackPage::Done => &w.done,
            CallbackPage::Failed => &w.failed,
            CallbackPage::Refused => &w.refused,
            CallbackPage::Taken => &w.taken,
            CallbackPage::NotFound => &w.not_found,
        }
    }
}

/// OVS's app mark, 96 px (made from `apps/desktop/assets/icon-master.png` by `apps/desktop/make-icons.mjs`; a copy
/// kept here so the core does not depend on the studio's build).
const APP_MARK_PNG: &[u8] = include_bytes!("../../assets/app-mark-96.png");
/// Hugging Face's logo, unmodified, from their brand assets (<https://huggingface.co/brand>):
/// <https://huggingface.co/datasets/huggingface/brand-assets/resolve/main/hf-logo.svg>. Used only to say the user
/// signed in with Hugging Face ("Branding" in <https://huggingface.co/docs/hub/oauth>: "You are free to use your own
/// design for the button").
const HF_LOGO_SVG: &[u8] = include_bytes!("../../assets/hf-logo.svg");

/// base64 with padding (RFC 4648 §4), for data: URIs.
fn base64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= c.len() {
                char::from(A[((n >> (18 - 6 * i)) & 63) as usize])
            } else {
                '='
            });
        }
    }
    out
}

/// The page's look: the studio's flat graphite (its values are those of the dialogs in styles.css), dark and light.
/// Inline only (the CSP allows no other style or script).
const PAGE_CSS: &str = "\
*{box-sizing:border-box}\
html{height:100%}\
body{margin:0;min-height:100%;display:grid;place-items:center;padding:24px;\
font:14px/1.5 'Segoe UI Variable Text','Segoe UI',-apple-system,BlinkMacSystemFont,'Malgun Gothic','Apple SD Gothic Neo',system-ui,sans-serif;\
color:#ececea;background:#0b0c0d}\
:lang(ko){word-break:keep-all}\
:lang(ja){font-family:'Segoe UI Variable Text','Segoe UI','Yu Gothic UI','Hiragino Sans','Noto Sans CJK JP',sans-serif;word-break:auto-phrase}\
:lang(zh-Hans){font-family:'Segoe UI Variable Text','Segoe UI','Microsoft YaHei UI','PingFang SC','Noto Sans CJK SC',sans-serif}\
:lang(zh-Hant){font-family:'Segoe UI Variable Text','Segoe UI','Microsoft JhengHei UI','PingFang TC','Noto Sans CJK TC',sans-serif}\
main{width:100%;max-width:380px;padding:32px 28px 26px;text-align:center;border-radius:8px;\
background:#212427;border:1px solid #3a3f43}\
.mark{display:block;width:56px;height:56px;margin:0 auto}\
.state{display:grid;place-items:center;width:36px;height:36px;margin:18px auto 12px;border-radius:50%}\
.state svg{width:20px;height:20px;fill:none;stroke-width:2.6;stroke-linecap:round;stroke-linejoin:round}\
.ok{background:#20332c}\
.ok svg{stroke:#35e0a1}\
.warn{background:#3a2f1f}\
.warn svg{stroke:#f0a23b}\
h1{margin:0 0 6px;font-size:18px;font-weight:600;line-height:1.35;text-wrap:balance}\
p{margin:0;color:#a4a4a0;text-wrap:balance}\
footer{display:flex;align-items:center;justify-content:center;gap:8px;margin:22px 0 -6px;padding-top:14px;\
border-top:1px solid #3a3f43;color:#a4a4a0;font-size:12px}\
footer img{width:22px;height:22px}\
@media (prefers-color-scheme:light){\
body{color:#1c1c1d;background:#d3d8da}\
main{background:#fff;border-color:#c4cacd}\
.ok{background:#d8efe5}\
.ok svg{stroke:#0b7a53}\
.warn{background:#f7e9d6}\
.warn svg{stroke:#c06f00}\
p,footer{color:#58585b}\
footer{border-top-color:#c4cacd}}";

/// The page's HTML: the app mark, a status mark, a title and one line; on `Done` a footer with Hugging Face's logo.
pub fn callback_html(kind: CallbackPage, lang: PageLang) -> String {
    let words = lang.words();
    let Said { title, line } = kind.said(&words);
    let state = if kind == CallbackPage::Done {
        "<div class=\"state ok\"><svg viewBox=\"0 0 24 24\"><path d=\"M5 12.5l4.5 4.5L19 7.5\"/></svg></div>"
    } else {
        "<div class=\"state warn\"><svg viewBox=\"0 0 24 24\"><path d=\"M12 6v7.5\"/><path d=\"M12 18v.01\"/></svg></div>"
    };
    let footer = if kind == CallbackPage::Done {
        let with = &words.with;
        format!(
            "<footer><img src=\"data:image/svg+xml;base64,{}\" alt=\"\" width=\"22\" height=\"22\"><span>{with}</span></footer>",
            base64(HF_LOGO_SVG)
        )
    } else {
        String::new()
    };
    format!(
        "<!doctype html><html lang=\"{}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <meta name=\"color-scheme\" content=\"dark light\"><title>Open VFX Studio</title>\
         <style>{PAGE_CSS}</style></head><body><main>\
         <img class=\"mark\" src=\"data:image/png;base64,{}\" alt=\"Open VFX Studio\" width=\"64\" height=\"64\">\
         {state}<h1>{title}</h1><p>{line}</p>{footer}</main></body></html>",
        lang.tag(),
        base64(APP_MARK_PNG),
    )
}

/// The page as an HTTP answer: no script, nothing loaded from anywhere (pictures are data: URIs), not kept.
fn page(status: &str, kind: CallbackPage, lang: PageLang) -> String {
    let body = callback_html(kind, lang);
    format!(
        "HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\n\
         cache-control: no-store\r\nreferrer-policy: no-referrer\r\nx-content-type-options: nosniff\r\n\
         content-security-policy: default-src 'none'; style-src 'unsafe-inline'; img-src data:\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

async fn read_head(s: &mut TcpStream) -> io::Result<String> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        if buf.len() > MAX_HEAD {
            return Err(io::Error::other("request head too large"));
        }
        let n = s.read(&mut chunk).await?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// Compares without stopping at the first difference.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// One browser connection.
async fn serve(mut s: TcpStream, flow: Arc<Flow>, tx: mpsc::Sender<Result<(), SignInError>>) {
    let Ok(Ok(head)) = tokio::time::timeout(READ_TIMEOUT, read_head(&mut s)).await else {
        return;
    };
    let target = head
        .lines()
        .next()
        .and_then(|l| l.strip_prefix("GET "))
        .and_then(|l| l.split(' ').next())
        .unwrap_or("");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut result = None;
    let reply = if path != "/callback" {
        page("404 Not Found", CallbackPage::NotFound, flow.deps.lang)
    } else {
        let params: Vec<(String, String)> = form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect();
        let get = |k: &str| params.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        if !get("state").is_some_and(|st| same(st, &flow.state)) {
            page("400 Bad Request", CallbackPage::Refused, flow.deps.lang)
        } else if flow.claimed.swap(true, Ordering::SeqCst) {
            page("409 Conflict", CallbackPage::Taken, flow.deps.lang)
        } else {
            let r = match (get("code"), get("error")) {
                (Some(code), None) if !code.is_empty() => {
                    let (f, code) = (flow.clone(), code.to_string());
                    tokio::task::spawn_blocking(move || {
                        complete(
                            f.deps.secrets.as_ref(),
                            f.deps.fetch.as_ref(),
                            &code,
                            &f.redirect_uri,
                            &f.verifier,
                        )
                    })
                    .await
                    .unwrap_or_else(|_| Err(SignInError::unreachable()))
                }
                (_, Some(_)) => Err(SignInError::denied()),
                _ => Err(SignInError::refused()),
            };
            let p = if r.is_ok() {
                page("200 OK", CallbackPage::Done, flow.deps.lang)
            } else {
                page("400 Bad Request", CallbackPage::Failed, flow.deps.lang)
            };
            result = Some(r);
            p
        }
    };
    let _ = s.write_all(reply.as_bytes()).await;
    let _ = s.shutdown().await;
    drop(s);
    if let Some(r) = result {
        let _ = tx.send(r).await;
    }
}

/// The sign-in waiting, if any (one at a time).
#[derive(Default)]
pub struct SignIns(Mutex<Option<tokio::task::AbortHandle>>);

impl SignIns {
    /// Starts a sign-in, replacing the one waiting; answers the authorize URL.
    pub async fn start(&self, deps: SignInDeps) -> io::Result<String> {
        let s = begin(deps).await?;
        let old = self
            .0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .replace(s.done.abort_handle());
        if let Some(old) = old {
            old.abort();
        }
        Ok(s.url)
    }
}
