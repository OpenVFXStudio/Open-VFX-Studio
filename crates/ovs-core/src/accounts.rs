//! The user's accounts with other services. For now one: Hugging Face, which gated models need.
//!
//! - `GET /api/accounts/huggingface` → `{connected, name, gatedRead, via, expired, invalid}`, from the stored entry
//!   (no network call).
//! - `PUT /api/accounts/huggingface {token}` → trims, checks, stores in the keychain with the name and `gatedRead`
//!   found, answers like GET. 400 `InvalidToken` (Hugging Face refused it), 502 `HubUnreachable` (no answer; nothing
//!   stored), 500 `Keychain`.
//! - `POST /api/accounts/huggingface/check` → asks Hugging Face now: renews an expired sign-in token first (with its
//!   refresh token), refreshes name/`gatedRead` in the entry and answers like GET; a refused token answers
//!   `invalid: true` and stays stored, marked invalid until a good check, a new token or a new sign-in; no answer is
//!   502 `HubUnreachable`.
//! - `POST /api/accounts/huggingface/sign-in {lang?}` → `{url}`: Sign in with Hugging Face ([`oauth`]); `lang` (`en` |
//!   `ko`, else English) is the language of the page the browser shows at the end.
//! - `DELETE /api/accounts/huggingface` → forgets it, answers like GET.
//!
//! Every change (a token saved, the account forgotten, a check that found it changed, a sign-in that ended) is an
//! `account` event with the account as GET answers it, so every surface that judges gated models hears it.
//!
//! An expired sign-in token with a refresh token reads as connected (it is renewed when used); without one it reads as
//! `connected: false, expired: true`.
//!
//! The token is only in the keychain: no answer, log or error message carries it.
pub mod oauth;

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::agent_install::Fetch;
use crate::chat::routes::MAX_KEY_LEN;
use crate::errors::{ApiError, ApiResult};
use crate::events::CoreEvent;
use crate::routes::{Body, Fields};
pub use crate::secrets::hf_token;
use crate::secrets::{
    HF_ACCOUNT, HfCredential, HfVia, Secrets, hf_entry_lock, hf_forget_unsaved, keeper, now_ms,
    read_hf_now, write_hf,
};
use crate::server::AppState;

/// Hugging Face's "who am I" endpoint.
pub const WHOAMI_URL: &str = "https://huggingface.co/api/whoami-v2";

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/accounts/huggingface",
            get(get_account).put(put_account).delete(delete_account),
        )
        .route("/api/accounts/huggingface/check", post(check_account))
        .route("/api/accounts/huggingface/sign-in", post(sign_in))
}

/// What `whoami-v2` said about a token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HfWho {
    pub name: Option<String>,
    /// Can this token download gated repositories (the ones the user has accepted the terms of)?
    pub gated_read: bool,
}

/// Why a check failed.
#[derive(Debug, PartialEq, Eq)]
pub enum CheckError {
    /// Hugging Face refused the token (401/403).
    Invalid,
    /// Hugging Face could not be reached, or answered something unusable.
    Unreachable(String),
}

/// Reads a `whoami-v2` answer. `gatedRead`: a `read`/`write`/`god` token reads gated repositories; a fine-grained one
/// only with `auth.accessToken.fineGrained.canReadGatedRepos`. Anything else (no access token in the answer) is false.
pub fn parse_whoami(body: &[u8]) -> Option<HfWho> {
    let v: Value = serde_json::from_slice(body).ok()?;
    let token = &v["auth"]["accessToken"];
    let gated_read = match token["role"].as_str() {
        Some("read" | "write" | "god") => true,
        Some("fineGrained") => token["fineGrained"]["canReadGatedRepos"].as_bool() == Some(true),
        _ => false,
    };
    Some(HfWho {
        name: v["name"].as_str().map(str::to_string),
        gated_read,
    })
}

/// Asks Hugging Face who `token` is. Blocking.
pub fn check_token(fetch: &dyn Fetch, token: &str) -> Result<HfWho, CheckError> {
    match fetch.get_bearer(WHOAMI_URL, token) {
        Ok(body) => parse_whoami(&body).ok_or_else(|| {
            CheckError::Unreachable("Hugging Face answered something unexpected".into())
        }),
        Err(e) => {
            let m = e.to_string();
            if m.starts_with("401") || m.starts_with("403") {
                Err(CheckError::Invalid)
            } else {
                Err(CheckError::Unreachable(m))
            }
        }
    }
}

fn not_connected() -> Value {
    json!({
        "connected": false, "name": null, "gatedRead": null, "via": null, "expired": false, "invalid": false
    })
}

fn answer(c: &HfCredential) -> Value {
    let dead = c.dead(now_ms());
    json!({
        "connected": !dead,
        "name": c.name,
        "gatedRead": c.gated_read,
        "via": match c.via { HfVia::Token => "token", HfVia::SignIn => "signIn" },
        "expired": dead,
        "invalid": c.invalid,
    })
}

/// The account as GET answers it, from the stored entry. Blocking (the keychain).
pub(crate) fn account_state(secrets: &dyn Secrets) -> Value {
    read_hf_now(secrets).map_or_else(not_connected, |c| answer(&c))
}

fn keychain(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Keychain",
        format!(
            "Could not save your Hugging Face account in {}: {e}. Try again; if it keeps failing, connect again.",
            keeper()
        ),
    )
}

/// A renewed sign-in that is in use but the keychain would not take (a check says so; downloads still use it).
fn keychain_unsaved() -> ApiError {
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Keychain",
        format!(
            "Could not save your Hugging Face account in {}. Try again; if it keeps failing, connect again.",
            keeper()
        ),
    )
}

/// Tells every surface the account is now `account` (not a sign-in's end: no `signIn`).
fn changed(app: &AppState, account: &Value) {
    app.models.forget_account_reads();
    app.svc.bus().emit(&CoreEvent::Account {
        provider: "huggingface".into(),
        sign_in: None,
        account: account.clone(),
        error: None,
    });
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> ApiResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))
}

async fn get_account(State(app): State<AppState>) -> ApiResult<Json<Value>> {
    let secrets = app.secrets.clone();
    blocking(move || account_state(secrets.as_ref()))
        .await
        .map(Json)
}

async fn sign_in(State(app): State<AppState>, Body(b): Body) -> ApiResult<Json<Value>> {
    let deps = oauth::SignInDeps {
        secrets: app.secrets.clone(),
        fetch: app.fetch.clone(),
        bus: app.svc.bus().clone(),
        shutdown: app.shutdown.clone(),
        lang: oauth::PageLang::from_tag(b.get("lang").and_then(Value::as_str)),
        connected: Some({
            let models = app.models.clone();
            Arc::new(move || models.forget_account_reads())
        }),
    };
    let url = app
        .sign_in
        .start(deps)
        .await
        .map_err(|e| ApiError::internal(format!("Could not start signing in: {e}")))?;
    Ok(Json(json!({ "url": url })))
}

fn hub_unreachable() -> ApiError {
    ApiError::new(
        StatusCode::BAD_GATEWAY,
        "HubUnreachable",
        "Could not reach Hugging Face. Check the connection and try again.",
    )
}

async fn check_account(State(app): State<AppState>) -> ApiResult<Json<Value>> {
    let (secrets, fetch) = (app.secrets.clone(), app.fetch.clone());
    let before = {
        let secrets = secrets.clone();
        blocking(move || account_state(secrets.as_ref())).await?
    };
    let after = blocking(move || {
        // Renewed first if due (under the entry lock).
        let c = match oauth::current(secrets.as_ref(), fetch.as_ref()) {
            Ok(Some((c, true))) => c,
            Ok(Some((_, false))) => return Err(keychain_unsaved()),
            Ok(None) => return Ok(not_connected()),
            Err(oauth::RenewError::Unreachable) => return Err(hub_unreachable()),
            Err(oauth::RenewError::Keychain(e)) => return Err(keychain(e)),
        };
        if c.dead(now_ms()) {
            return Ok(answer(&c));
        }
        let checked = c.token;
        let result = check_token(fetch.as_ref(), &checked);
        if let Err(CheckError::Unreachable(_)) = result {
            return Err(hub_unreachable());
        }
        // A token saved while Hugging Face was asked (a sign-in, a PUT, a renewal) wins: this answer was about the
        // old one.
        let _entry = hf_entry_lock();
        let Some(mut c) = read_hf_now(secrets.as_ref()) else {
            return Ok(not_connected());
        };
        if c.token != checked {
            return Ok(answer(&c));
        }
        match result {
            Ok(who) => {
                c.name = who.name.or(c.name);
                // A sign-in's gated access is the scope Hugging Face granted (kept from the token answer).
                if c.via == HfVia::Token {
                    c.gated_read = Some(who.gated_read);
                }
                c.invalid = false;
            }
            Err(_) => c.invalid = true,
        }
        write_hf(secrets.as_ref(), &c).map_err(keychain)?;
        Ok(answer(&c))
    })
    .await??;
    if after != before {
        changed(&app, &after);
    }
    Ok(Json(after))
}

async fn put_account(State(app): State<AppState>, Body(b): Body) -> ApiResult<Json<Value>> {
    let f = Fields::of(&b)?;
    let token = f
        .opt_str_len("token", 0, None)?
        .ok_or_else(|| f.required("token"))?
        .trim()
        .to_string();
    if token.is_empty() {
        return Err(ApiError::invalid("token: Required"));
    }
    if token.encode_utf16().count() > MAX_KEY_LEN {
        return Err(ApiError::invalid(format!(
            "token: String must contain at most {MAX_KEY_LEN} character(s)"
        )));
    }
    let (secrets, fetch): (_, Arc<dyn Fetch>) = (app.secrets.clone(), app.fetch.clone());
    let account = blocking(move || {
        let who = check_token(fetch.as_ref(), &token).map_err(|e| match e {
            CheckError::Invalid => ApiError::new(
                StatusCode::BAD_REQUEST,
                "InvalidToken",
                "Hugging Face did not accept that token. Copy it again from huggingface.co/settings/tokens.",
            ),
            CheckError::Unreachable(_) => ApiError::new(
                StatusCode::BAD_GATEWAY,
                "HubUnreachable",
                "Could not reach Hugging Face to check the token. Check the connection and try again; nothing was saved.",
            ),
        })?;
        let mut c = HfCredential::pasted(token);
        c.name = who.name.clone();
        c.gated_read = Some(who.gated_read);
        let _entry = hf_entry_lock();
        write_hf(secrets.as_ref(), &c).map_err(|e| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Keychain",
                format!("Could not save your Hugging Face token in {}: {e}. Try again; if it keeps failing, paste it again.", keeper()),
            )
        })?;
        hf_forget_unsaved(secrets.as_ref());
        Ok::<_, ApiError>(answer(&c))
    })
    .await??;
    changed(&app, &account);
    Ok(Json(account))
}

async fn delete_account(State(app): State<AppState>) -> ApiResult<Json<Value>> {
    let secrets = app.secrets.clone();
    blocking(move || {
        let _entry = hf_entry_lock();
        let gone = secrets.delete(HF_ACCOUNT);
        if gone.is_ok() {
            hf_forget_unsaved(secrets.as_ref());
        }
        gone
    })
    .await?
    .map_err(|e| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Keychain",
            format!(
                "Could not remove your Hugging Face sign-in from {}: {e}. Try again.",
                keeper()
            ),
        )
    })?;
    let account = not_connected();
    changed(&app, &account);
    Ok(Json(account))
}
