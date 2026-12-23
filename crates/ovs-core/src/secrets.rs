//! The agents' API keys, kept in the OS keychain (Windows Credential Manager, macOS Keychain, the Secret Service on
//! Linux) under the service [`SERVICE`]. Never in `settings.json`, logs, events or HTTP responses.
use std::collections::HashMap;
use std::io;
use std::sync::Mutex;

/// The keychain service name.
pub const SERVICE: &str = "open-vfx-studio";
/// The accounts (key providers) a key can be stored for.
pub const PROVIDERS: [&str; 2] = ["anthropic", "openai"];

/// What a user knows the OS keychain as, for messages: "saved in {}".
pub fn keeper() -> &'static str {
    keeper_on(std::env::consts::OS)
}

fn keeper_on(os: &str) -> &'static str {
    match os {
        "macos" => "the Mac's keychain",
        "windows" => "Windows Credential Manager",
        _ => "this computer's keyring",
    }
}

#[cfg(test)]
mod keeper_test {
    #[test]
    fn is_named_as_each_system_names_it() {
        assert_eq!(super::keeper_on("macos"), "the Mac's keychain");
        assert_eq!(super::keeper_on("windows"), "Windows Credential Manager");
    }
}

/// Where the agents' keys live. All calls may block (the OS keychain).
pub trait Secrets: Send + Sync {
    /// The stored key, or `None` (also when the keychain cannot be read).
    fn get(&self, account: &str) -> Option<String>;
    fn set(&self, account: &str, value: &str) -> io::Result<()>;
    /// Removes the key; removing a key that is not there is fine.
    fn delete(&self, account: &str) -> io::Result<()>;
    /// Where this store keeps a renewed Hugging Face credential the keychain refused to save, for this process (see
    /// [`hf_save`]). `None` (the default): nowhere; a refused renewal is not kept.
    fn hf_kept(&self) -> Option<&HfKept> {
        None
    }
}

/// The OS keychain.
pub struct KeychainSecrets;

/// The OS keychain is one for the whole process, so every [`KeychainSecrets`] shares this.
static KEYCHAIN_HF_KEPT: HfKept = HfKept::new();

fn entry(account: &str) -> io::Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, account).map_err(io::Error::other)
}

impl Secrets for KeychainSecrets {
    fn get(&self, account: &str) -> Option<String> {
        entry(account).ok()?.get_password().ok()
    }

    fn set(&self, account: &str, value: &str) -> io::Result<()> {
        entry(account)?
            .set_password(value)
            .map_err(io::Error::other)
    }

    fn delete(&self, account: &str) -> io::Result<()> {
        match entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(io::Error::other(e)),
        }
    }

    fn hf_kept(&self) -> Option<&HfKept> {
        Some(&KEYCHAIN_HF_KEPT)
    }
}

/// In memory (tests, and a core that must not touch the user's keychain). Each one keeps its own renewal.
#[derive(Default)]
pub struct MemorySecrets {
    entries: Mutex<HashMap<String, String>>,
    kept: HfKept,
}

impl Secrets for MemorySecrets {
    fn get(&self, account: &str) -> Option<String> {
        self.entries.lock().ok()?.get(account).cloned()
    }

    fn set(&self, account: &str, value: &str) -> io::Result<()> {
        self.entries
            .lock()
            .map_err(|_| io::Error::other("poisoned"))?
            .insert(account.to_string(), value.to_string());
        Ok(())
    }

    fn delete(&self, account: &str) -> io::Result<()> {
        self.entries
            .lock()
            .map_err(|_| io::Error::other("poisoned"))?
            .remove(account);
        Ok(())
    }

    fn hf_kept(&self) -> Option<&HfKept> {
        Some(&self.kept)
    }
}

/// Where keys and sign-ins go: `memory` (or any word but `keychain`) keeps them in this process only, gone when it ends.
/// For instances started to check something and for tests: the keychain is one for the whole computer, whatever
/// `OVS_HOME` says, so without it they read, and can delete, the user's own. Unset, as in every installed OVS: the
/// keychain.
pub const PLACE_ENV: &str = "OVS_SECRETS";

/// The store that `place` (what [`PLACE_ENV`] says) names.
pub fn store(place: Option<&str>) -> std::sync::Arc<dyn Secrets> {
    match place.map(str::trim) {
        None | Some("" | "keychain") => std::sync::Arc::new(KeychainSecrets),
        Some(_) => std::sync::Arc::new(MemorySecrets::default()),
    }
}

/// The keychain account of the user's Hugging Face account (a token pasted, or a sign-in's). Kept apart from the agent
/// [`PROVIDERS`]: it is not an agent key and is not part of the agent settings.
pub const HF_ACCOUNT: &str = "huggingface";

/// How the Hugging Face credential was obtained.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum HfVia {
    /// Pasted by the user.
    #[serde(rename = "token")]
    Token,
    /// Sign in with Hugging Face (OAuth).
    #[serde(rename = "signIn")]
    SignIn,
}

/// What the `huggingface` keychain entry holds, as JSON.
#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HfCredential {
    pub token: String,
    pub via: HfVia,
    /// When a sign-in's token ends (ms since the epoch).
    #[serde(rename = "expiresAt", default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    #[serde(
        rename = "refreshToken",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub refresh_token: Option<String>,
    /// The Hugging Face user name, as last checked (`None`: not checked yet, or an older entry).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Whether the token can read gated repositories, as last checked.
    #[serde(rename = "gatedRead", default, skip_serializing_if = "Option::is_none")]
    pub gated_read: Option<bool>,
    /// The last check found Hugging Face refusing the token (401/403). A good check, a new token or a new sign-in
    /// clears it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invalid: bool,
}

impl std::fmt::Debug for HfCredential {
    /// Never prints the token or the refresh token.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HfCredential")
            .field("token", &"<redacted>")
            .field("via", &self.via)
            .field("expires_at", &self.expires_at)
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "<redacted>"),
            )
            .field("name", &self.name)
            .field("gated_read", &self.gated_read)
            .field("invalid", &self.invalid)
            .finish()
    }
}

impl HfCredential {
    /// A pasted token.
    pub fn pasted(token: impl Into<String>) -> HfCredential {
        HfCredential {
            token: token.into(),
            via: HfVia::Token,
            expires_at: None,
            refresh_token: None,
            name: None,
            gated_read: None,
            invalid: false,
        }
    }

    /// Has the token passed its `expiresAt`, or will it within [`EXPIRY_MARGIN_MS`] (a pasted token never expires)?
    pub fn expired(&self, now_ms: u64) -> bool {
        self.expires_at
            .is_some_and(|t| t <= now_ms.saturating_add(EXPIRY_MARGIN_MS))
    }

    /// Expired, with nothing to renew it: reads as not connected.
    pub fn dead(&self, now_ms: u64) -> bool {
        self.expired(now_ms) && self.refresh_token.is_none()
    }
}

/// A token is treated as expired this long before its `expiresAt`, so it is not sent just as it ends.
pub const EXPIRY_MARGIN_MS: u64 = 60_000;

static HF_ENTRY: Mutex<()> = Mutex::new(());

/// Serialises renewals and writes of the [`HF_ACCOUNT`] entry, process-wide. A blocking lock (the keychain and the
/// token endpoint are blocking calls): take it only on a blocking thread, never across an `.await`. Readers
/// ([`read_hf_now`]) do not take it.
pub fn hf_entry_lock() -> std::sync::MutexGuard<'static, ()> {
    HF_ENTRY.lock().unwrap_or_else(|p| p.into_inner())
}

/// Milliseconds since the epoch, now.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// The stored credential. A plain (non-JSON) string, as an older build stored, counts as a pasted token.
pub fn read_hf(secrets: &dyn Secrets) -> Option<HfCredential> {
    parse_hf(&secrets.get(HF_ACCOUNT)?)
}

fn parse_hf(raw: &str) -> Option<HfCredential> {
    match serde_json::from_str::<HfCredential>(raw) {
        Ok(c) if !c.token.is_empty() => Some(c),
        Ok(_) => None,
        Err(_) if !raw.trim().is_empty() && !raw.trim_start().starts_with('{') => {
            Some(HfCredential::pasted(raw.trim()))
        }
        Err(_) => None,
    }
}

/// Stores the credential (replacing any).
pub fn write_hf(secrets: &dyn Secrets, c: &HfCredential) -> io::Result<()> {
    secrets.set(
        HF_ACCOUNT,
        &serde_json::to_string(c).map_err(io::Error::other)?,
    )
}

/// A renewed credential the keychain refused to store, kept for this process (see [`hf_save`]).
struct Unsaved {
    /// The stored entry it replaces, as it was when the write failed (`None`: that read failed too; the next entry
    /// read is taken as it). If the entry is another one now (another process or a new sign-in wrote), the credential
    /// here is older and is dropped.
    stored: Option<String>,
    credential: HfCredential,
}

/// The slot of a [`Secrets`] store for a renewed Hugging Face credential the keychain refused to save (see
/// [`hf_save`]). Its own short lock, never held across a keychain call, so readers never wait for [`hf_entry_lock`].
#[derive(Default)]
pub struct HfKept(Mutex<Option<Unsaved>>);

impl HfKept {
    pub const fn new() -> HfKept {
        HfKept(Mutex::new(None))
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Unsaved>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// The credential in use: a renewed one the keychain could not store yet (kept in memory, for this process) in
/// preference to the stale stored entry, else the stored entry. The kept one is dropped only when the store answers
/// with another entry; a read that fails (`None`) keeps and uses it. Does not take [`hf_entry_lock`], so it is safe
/// on any thread; still a keychain read (blocks briefly).
pub fn read_hf_now(secrets: &dyn Secrets) -> Option<HfCredential> {
    let raw = secrets.get(HF_ACCOUNT);
    if let Some(kept) = secrets.hf_kept() {
        let mut slot = kept.slot();
        if let Some(u) = slot.as_mut() {
            match (&raw, &u.stored) {
                (Some(now), Some(was)) if now != was => *slot = None,
                (Some(now), None) => {
                    u.stored = Some(now.clone());
                    return Some(u.credential.clone());
                }
                _ => return Some(u.credential.clone()),
            }
        }
    }
    parse_hf(&raw?)
}

/// Whether a credential is kept in memory only (the keychain refused it) for `secrets`.
pub fn hf_unsaved(secrets: &dyn Secrets) -> bool {
    secrets.hf_kept().is_some_and(|k| k.slot().is_some())
}

/// Stores the credential, with [`hf_entry_lock`] held. A refused write keeps the credential in memory for this
/// process, in the store's [`Secrets::hf_kept`] (later reads use it; the next `accounts::oauth::current` retries the
/// write) and returns the error; a good write clears it.
pub fn hf_save(secrets: &dyn Secrets, c: &HfCredential) -> io::Result<()> {
    match write_hf(secrets, c) {
        Ok(()) => {
            hf_forget_unsaved(secrets);
            Ok(())
        }
        Err(e) => {
            if let Some(kept) = secrets.hf_kept() {
                let stored = secrets.get(HF_ACCOUNT);
                let mut slot = kept.slot();
                // A failed read: the entry it replaces is still the one an earlier kept renewal replaced.
                let stored = stored.or_else(|| slot.as_ref().and_then(|u| u.stored.clone()));
                *slot = Some(Unsaved {
                    stored,
                    credential: c.clone(),
                });
            }
            Err(e)
        }
    }
}

/// Forgets a credential kept in memory for `secrets` (a disconnect, a new token or sign-in).
pub fn hf_forget_unsaved(secrets: &dyn Secrets) {
    if let Some(kept) = secrets.hf_kept() {
        *kept.slot() = None;
    }
}

/// The stored Hugging Face token, as it is (offline: an expired sign-in token is not renewed here). A download uses
/// `accounts::oauth::fresh_hf_token_result`, which renews it.
pub fn hf_token(secrets: &dyn Secrets) -> Option<String> {
    read_hf(secrets).map(|c| c.token)
}
