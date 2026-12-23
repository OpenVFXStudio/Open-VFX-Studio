//! The Hugging Face account: a pasted token is checked with `whoami-v2`, kept in the keychain, never answered back.
//! The Hub is a fake `Fetch`; the keychain is `MemorySecrets` (or a `Secrets` that refuses).
use crate::common;

use std::io;
use std::sync::{Arc, Mutex};

use common::{Boot, Core};
use ovs_core::agent_install::Fetch;
use ovs_core::secrets::{HF_ACCOUNT, MemorySecrets, Secrets, hf_token};
use serde_json::{Value, json};

/// A `whoami-v2` answer, in the shape Hugging Face documents (its OpenAPI spec, `GET /api/whoami-v2`, 200): `name`,
/// and `auth.accessToken.role` (`read` | `write` | `god` | `fineGrained`); a fine-grained token also has
/// `auth.accessToken.fineGrained.canReadGatedRepos` (boolean: "all public gated repos the user has access to").
fn whoami(role: &str, fine: Option<Value>) -> Vec<u8> {
    let mut access =
        json!({ "displayName": "ovs", "role": role, "createdAt": "2026-12-09T00:00:00.000Z" });
    if let Some(f) = fine {
        access["fineGrained"] = f;
    }
    serde_json::to_vec(&json!({
        "type": "user", "id": "x", "name": "ada", "fullname": "Ada", "email": "ada@example.com",
        "auth": { "type": "access_token", "accessToken": access }
    }))
    .unwrap()
}

/// What the fake Hub answers for a bearer.
type Answer = Box<dyn Fn(&str) -> io::Result<Vec<u8>> + Send + Sync>;

/// What the fake Hub answers for a form POST (the OAuth token endpoint): url, form fields.
/// A form POST seen: url, fields.
type Posted = (String, Vec<(String, String)>);

type FormAnswer = Box<dyn Fn(&str, &[(String, String)]) -> io::Result<Vec<u8>> + Send + Sync>;

struct FakeHub {
    answer: Answer,
    form: Option<FormAnswer>,
    asked: Mutex<Vec<(String, String)>>,
    posted: Mutex<Vec<Posted>>,
}

impl FakeHub {
    fn new(answer: impl Fn(&str) -> io::Result<Vec<u8>> + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(FakeHub {
            answer: Box::new(answer),
            form: None,
            asked: Mutex::new(Vec::new()),
            posted: Mutex::new(Vec::new()),
        })
    }
    /// A Hub with an OAuth token endpoint too.
    fn oauth(
        answer: impl Fn(&str) -> io::Result<Vec<u8>> + Send + Sync + 'static,
        form: impl Fn(&str, &[(String, String)]) -> io::Result<Vec<u8>> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(FakeHub {
            answer: Box::new(answer),
            form: Some(Box::new(form)),
            asked: Mutex::new(Vec::new()),
            posted: Mutex::new(Vec::new()),
        })
    }
    fn asked(&self) -> Vec<(String, String)> {
        self.asked.lock().unwrap().clone()
    }
    fn posted(&self) -> Vec<Posted> {
        self.posted.lock().unwrap().clone()
    }
}

impl Fetch for FakeHub {
    fn get(&self, url: &str) -> io::Result<Vec<u8>> {
        Err(io::Error::other(format!(
            "unexpected unauthenticated {url}"
        )))
    }
    fn get_bearer(&self, url: &str, token: &str) -> io::Result<Vec<u8>> {
        self.asked
            .lock()
            .unwrap()
            .push((url.to_string(), token.to_string()));
        (self.answer)(token)
    }
    fn post_form(&self, url: &str, form: &[(&str, &str)]) -> io::Result<Vec<u8>> {
        let form: Vec<(String, String)> = form
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        self.posted
            .lock()
            .unwrap()
            .push((url.to_string(), form.clone()));
        match &self.form {
            Some(f) => f(url, &form),
            None => Err(io::Error::other(format!("unexpected form POST {url}"))),
        }
    }
}

/// A keychain that refuses to store.
struct Locked;
impl Secrets for Locked {
    fn get(&self, _: &str) -> Option<String> {
        None
    }
    fn set(&self, _: &str, _: &str) -> io::Result<()> {
        Err(io::Error::other("keychain is locked"))
    }
    fn delete(&self, _: &str) -> io::Result<()> {
        Ok(())
    }
}

async fn boot(hub: Arc<FakeHub>, secrets: Arc<dyn Secrets>) -> Core {
    Core::boot_with(Boot {
        fetch: Some(hub),
        secrets: Some(secrets),
        ..Default::default()
    })
    .await
}

fn refused(code: &str) -> io::Result<Vec<u8>> {
    Err(io::Error::other(format!("{code} Unauthorized")))
}

#[tokio::test(flavor = "multi_thread")]
async fn connects_with_a_valid_token_and_says_who() {
    let hub = FakeHub::new(|_| Ok(whoami("read", None)));
    let secrets = Arc::new(MemorySecrets::default());
    let core = boot(hub.clone(), secrets.clone()).await;

    let before = core.get("/api/accounts/huggingface").await;
    assert_eq!(before.status, 200);
    assert_eq!(before.json()["connected"], false);
    assert!(
        hub.asked().is_empty(),
        "nothing to check when not connected"
    );

    let put = core
        .api(
            "PUT",
            "/api/accounts/huggingface",
            Some(json!({ "token": "hf_secret123" })),
        )
        .await;
    assert_eq!(put.status, 200, "{}", put.text());
    let j = put.json();
    assert_eq!(j["connected"], true);
    assert_eq!(j["name"], "ada");
    assert_eq!(j["gatedRead"], true);
    assert_eq!(j["via"], "token");
    assert_eq!(j["expired"], false);
    assert!(!put.text().contains("hf_secret123"));
    assert_eq!(
        hub.asked(),
        vec![(
            "https://huggingface.co/api/whoami-v2".to_string(),
            "hf_secret123".to_string()
        )]
    );
    assert_eq!(hf_token(secrets.as_ref()).as_deref(), Some("hf_secret123"));

    let got = core.get("/api/accounts/huggingface").await;
    assert_eq!(got.json()["connected"], true);
    assert_eq!(got.json()["name"], "ada");
    assert!(!got.text().contains("hf_secret123"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pasted_token_is_trimmed() {
    let hub = FakeHub::new(|_| Ok(whoami("write", None)));
    let secrets = Arc::new(MemorySecrets::default());
    let core = boot(hub.clone(), secrets.clone()).await;
    let put = core
        .api(
            "PUT",
            "/api/accounts/huggingface",
            Some(json!({ "token": "  hf_abc\r\n" })),
        )
        .await;
    assert_eq!(put.status, 200, "{}", put.text());
    assert_eq!(hub.asked()[0].1, "hf_abc");
    assert_eq!(hf_token(secrets.as_ref()).as_deref(), Some("hf_abc"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invalid_token_is_refused_and_not_stored() {
    let hub = FakeHub::new(|_| refused("401"));
    let secrets = Arc::new(MemorySecrets::default());
    let core = boot(hub, secrets.clone()).await;
    let put = core
        .api(
            "PUT",
            "/api/accounts/huggingface",
            Some(json!({ "token": "hf_bad" })),
        )
        .await;
    assert_eq!(put.status, 400);
    assert_eq!(put.json()["error"]["code"], "InvalidToken");
    assert!(!put.text().contains("hf_bad"));
    assert_eq!(secrets.get(HF_ACCOUNT), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn unreachable_hub_is_not_invalid() {
    let hub = FakeHub::new(|_| Err(io::Error::other("dns error")));
    let secrets = Arc::new(MemorySecrets::default());
    let core = boot(hub, secrets.clone()).await;
    let put = core
        .api(
            "PUT",
            "/api/accounts/huggingface",
            Some(json!({ "token": "hf_ok" })),
        )
        .await;
    assert_eq!(put.status, 502);
    assert_eq!(put.json()["error"]["code"], "HubUnreachable");
    assert_eq!(secrets.get(HF_ACCOUNT), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_keychain_failure_says_so() {
    let hub = FakeHub::new(|_| Ok(whoami("read", None)));
    let core = boot(hub, Arc::new(Locked)).await;
    let put = core
        .api(
            "PUT",
            "/api/accounts/huggingface",
            Some(json!({ "token": "hf_ok" })),
        )
        .await;
    assert_eq!(put.status, 500);
    assert_eq!(put.json()["error"]["code"], "Keychain");
    assert!(!put.text().contains("hf_ok"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_without_gated_read_is_kept_but_says_so() {
    let hub = FakeHub::new(|_| {
        Ok(whoami(
            "fineGrained",
            Some(
                json!({ "scoped": [], "global": ["discussion.write"], "canReadGatedRepos": false }),
            ),
        ))
    });
    let secrets = Arc::new(MemorySecrets::default());
    let core = boot(hub, secrets.clone()).await;
    let put = core
        .api(
            "PUT",
            "/api/accounts/huggingface",
            Some(json!({ "token": "hf_fine" })),
        )
        .await;
    assert_eq!(put.status, 200, "{}", put.text());
    assert_eq!(put.json()["connected"], true);
    assert_eq!(put.json()["gatedRead"], false);
    assert_eq!(hf_token(secrets.as_ref()).as_deref(), Some("hf_fine"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fine_grained_token_with_gated_read_can_read_gated() {
    let hub = FakeHub::new(|_| {
        Ok(whoami(
            "fineGrained",
            Some(json!({ "scoped": [], "canReadGatedRepos": true })),
        ))
    });
    let core = boot(hub, Arc::new(MemorySecrets::default())).await;
    let put = core
        .api(
            "PUT",
            "/api/accounts/huggingface",
            Some(json!({ "token": "hf_fine" })),
        )
        .await;
    assert_eq!(put.json()["gatedRead"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn disconnect_forgets_it() {
    let hub = FakeHub::new(|_| Ok(whoami("read", None)));
    let secrets = Arc::new(MemorySecrets::default());
    let core = boot(hub, secrets.clone()).await;
    core.api(
        "PUT",
        "/api/accounts/huggingface",
        Some(json!({ "token": "hf_ok" })),
    )
    .await;
    let del = core.api("DELETE", "/api/accounts/huggingface", None).await;
    assert_eq!(del.status, 200);
    assert_eq!(del.json()["connected"], false);
    assert_eq!(secrets.get(HF_ACCOUNT), None);
    let got = core.get("/api/accounts/huggingface").await;
    assert_eq!(got.json()["connected"], false);
}

/// The keychain is one for the whole computer: a check or a test of OVS must not read or delete its owner's sign-ins.
#[test]
fn a_check_or_a_test_keeps_out_of_the_keychain() {
    use ovs_core::secrets::{PLACE_ENV, store};
    // From .cargo/config.toml; a test binary started by hand needs it too.
    let place = std::env::var(PLACE_ENV).ok();
    assert_eq!(place.as_deref(), Some("memory"), "{PLACE_ENV}");
    let one = store(place.as_deref());
    one.set("ovs-test", "kept here only").unwrap();
    assert_eq!(one.get("ovs-test").as_deref(), Some("kept here only"));
    // Another instance on the same computer sees nothing of it.
    assert_eq!(store(Some("memory")).get("ovs-test"), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_from_an_older_build_is_read_as_a_pasted_one() {
    let s = MemorySecrets::default();
    s.set(HF_ACCOUNT, "hf_plain").unwrap();
    assert_eq!(hf_token(&s).as_deref(), Some("hf_plain"));
    s.set(
        HF_ACCOUNT,
        r#"{"token":"hf_json","via":"signIn","expiresAt":1,"refreshToken":"r"}"#,
    )
    .unwrap();
    assert_eq!(hf_token(&s).as_deref(), Some("hf_json"));
}

#[tokio::test(flavor = "multi_thread")]
async fn get_answers_from_the_stored_entry_without_asking_the_hub() {
    let hub = FakeHub::new(|_| Ok(whoami("read", None)));
    let core = boot(hub.clone(), Arc::new(MemorySecrets::default())).await;
    core.api(
        "PUT",
        "/api/accounts/huggingface",
        Some(json!({ "token": "hf_ok" })),
    )
    .await;
    assert_eq!(hub.asked().len(), 1);
    for _ in 0..2 {
        let got = core.get("/api/accounts/huggingface").await.json();
        assert_eq!(got["connected"], true);
        assert_eq!(got["name"], "ada");
        assert_eq!(got["gatedRead"], true);
        assert_eq!(got["invalid"], false);
    }
    assert_eq!(hub.asked().len(), 1, "GET must not call the Hub");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_entry_without_name_reads_with_nulls() {
    let hub = FakeHub::new(|_| Err(io::Error::other("no network")));
    let secrets = Arc::new(MemorySecrets::default());
    secrets
        .set(HF_ACCOUNT, r#"{"token":"hf_old","via":"token"}"#)
        .unwrap();
    let core = boot(hub.clone(), secrets).await;
    let got = core.get("/api/accounts/huggingface").await.json();
    assert_eq!(got["connected"], true);
    assert!(got["name"].is_null());
    assert!(got["gatedRead"].is_null());
    assert!(hub.asked().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn connecting_disconnecting_and_a_changed_check_tell_every_surface() {
    // The model store and the jobs list judge gated models by the account: every change is an `account` event, not
    // only a sign-in's end.
    let ok = Arc::new(Mutex::new(true));
    let answer = ok.clone();
    let hub = FakeHub::new(move |_| {
        if *answer.lock().unwrap() {
            Ok(whoami("read", None))
        } else {
            refused("401")
        }
    });
    let secrets = Arc::new(MemorySecrets::default());
    let core = boot(hub, secrets).await;
    let mut ev = core.events().await;

    let put = core
        .api(
            "PUT",
            "/api/accounts/huggingface",
            Some(json!({ "token": "hf_ok" })),
        )
        .await;
    assert_eq!(put.status, 200, "{}", put.text());
    let e = ev.wait_for(|e| e["type"] == "account").await;
    assert_eq!(e["provider"], "huggingface");
    assert!(e.get("signIn").is_none(), "not a sign-in: {e}");
    assert_eq!(e["account"]["connected"], true);
    assert_eq!(e["account"]["name"], "ada");
    assert!(!e.to_string().contains("hf_ok"), "{e}");

    // A check that finds the token refused changes the account: said too.
    *ok.lock().unwrap() = false;
    let c = core
        .api("POST", "/api/accounts/huggingface/check", Some(json!({})))
        .await;
    assert_eq!(c.status, 200, "{}", c.text());
    let e = ev.wait_for(|e| e["type"] == "account").await;
    assert_eq!(e["account"]["invalid"], true, "{e}");

    let del = core.api("DELETE", "/api/accounts/huggingface", None).await;
    assert_eq!(del.status, 200);
    let e = ev.wait_for(|e| e["type"] == "account").await;
    assert_eq!(e["account"]["connected"], false, "{e}");
    assert!(e.get("signIn").is_none(), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn check_refreshes_name_and_gated_read() {
    let secrets = Arc::new(MemorySecrets::default());
    secrets
        .set(HF_ACCOUNT, r#"{"token":"hf_old","via":"token"}"#)
        .unwrap();
    let hub = FakeHub::new(|_| Ok(whoami("write", None)));
    let core = boot(hub.clone(), secrets).await;
    let c = core
        .api("POST", "/api/accounts/huggingface/check", Some(json!({})))
        .await;
    assert_eq!(c.status, 200, "{}", c.text());
    assert_eq!(c.json()["name"], "ada");
    assert_eq!(c.json()["gatedRead"], true);
    assert_eq!(c.json()["invalid"], false);
    let got = core.get("/api/accounts/huggingface").await.json();
    assert_eq!(got["name"], "ada");
    assert_eq!(hub.asked().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn check_on_a_revoked_token_says_invalid_and_keeps_it() {
    let secrets = Arc::new(MemorySecrets::default());
    secrets
        .set(
            HF_ACCOUNT,
            r#"{"token":"hf_gone","via":"token","name":"ada","gatedRead":true}"#,
        )
        .unwrap();
    let hub = FakeHub::new(|_| refused("401"));
    let core = boot(hub, secrets.clone()).await;
    let c = core
        .api("POST", "/api/accounts/huggingface/check", Some(json!({})))
        .await;
    assert_eq!(c.status, 200);
    assert_eq!(c.json()["connected"], true);
    assert_eq!(c.json()["invalid"], true);
    assert!(!c.text().contains("hf_gone"));
    assert_eq!(hf_token(secrets.as_ref()).as_deref(), Some("hf_gone"));
}

#[tokio::test(flavor = "multi_thread")]
async fn check_with_the_hub_unreachable_is_502() {
    let secrets = Arc::new(MemorySecrets::default());
    secrets
        .set(HF_ACCOUNT, r#"{"token":"hf_x","via":"token"}"#)
        .unwrap();
    let hub = FakeHub::new(|_| Err(io::Error::other("timed out")));
    let core = boot(hub, secrets).await;
    let c = core
        .api("POST", "/api/accounts/huggingface/check", Some(json!({})))
        .await;
    assert_eq!(c.status, 502);
    assert_eq!(c.json()["error"]["code"], "HubUnreachable");
}

#[tokio::test(flavor = "multi_thread")]
async fn check_when_not_connected_says_so() {
    let hub = FakeHub::new(|_| Ok(whoami("read", None)));
    let core = boot(hub.clone(), Arc::new(MemorySecrets::default())).await;
    let c = core
        .api("POST", "/api/accounts/huggingface/check", Some(json!({})))
        .await;
    assert_eq!(c.status, 200);
    assert_eq!(c.json()["connected"], false);
    assert!(hub.asked().is_empty());
}

#[test]
fn debug_of_a_credential_hides_the_secrets() {
    let c = ovs_core::secrets::HfCredential {
        token: "hf_supersecret".into(),
        via: ovs_core::secrets::HfVia::SignIn,
        expires_at: Some(1),
        refresh_token: Some("refresh_supersecret".into()),
        name: Some("ada".into()),
        gated_read: Some(true),
        invalid: false,
    };
    let d = format!("{c:?}");
    assert!(!d.contains("hf_supersecret"), "{d}");
    assert!(!d.contains("refresh_supersecret"), "{d}");
}

// ---- R2: a refused check is remembered ----

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_check_is_remembered_until_a_new_token() {
    let refuse = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let r = refuse.clone();
    let hub = FakeHub::new(move |_| {
        if r.load(std::sync::atomic::Ordering::SeqCst) {
            refused("401")
        } else {
            Ok(whoami("read", None))
        }
    });
    let secrets = Arc::new(MemorySecrets::default());
    secrets
        .set(
            HF_ACCOUNT,
            r#"{"token":"hf_gone","via":"token","name":"ada"}"#,
        )
        .unwrap();
    let core = boot(hub.clone(), secrets.clone()).await;
    let c = core
        .api("POST", "/api/accounts/huggingface/check", Some(json!({})))
        .await;
    assert_eq!(c.json()["invalid"], true);
    let got = core.get("/api/accounts/huggingface").await.json();
    assert_eq!(got["invalid"], true, "GET reports the refused check");
    assert_eq!(got["connected"], true);
    assert_eq!(hub.asked().len(), 1, "GET still asks nobody");

    refuse.store(false, std::sync::atomic::Ordering::SeqCst);
    let put = core
        .api(
            "PUT",
            "/api/accounts/huggingface",
            Some(json!({ "token": "hf_new" })),
        )
        .await;
    assert_eq!(put.json()["invalid"], false);
    assert_eq!(
        core.get("/api/accounts/huggingface").await.json()["invalid"],
        false
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_good_check_clears_invalid() {
    let secrets = Arc::new(MemorySecrets::default());
    secrets
        .set(
            HF_ACCOUNT,
            r#"{"token":"hf_back","via":"token","name":"ada","invalid":true}"#,
        )
        .unwrap();
    let core = boot(FakeHub::new(|_| Ok(whoami("read", None))), secrets).await;
    assert_eq!(
        core.get("/api/accounts/huggingface").await.json()["invalid"],
        true
    );
    let c = core
        .api("POST", "/api/accounts/huggingface/check", Some(json!({})))
        .await;
    assert_eq!(c.json()["invalid"], false);
    assert_eq!(
        core.get("/api/accounts/huggingface").await.json()["invalid"],
        false
    );
}

// ---- Task 1b: Sign in with Hugging Face (OAuth 2 authorization code + PKCE, loopback redirect) ----
//
// Hugging Face's OAuth (https://huggingface.co/docs/hub/oauth, https://huggingface.co/.well-known/openid-configuration):
// authorize https://huggingface.co/oauth/authorize, token https://huggingface.co/oauth/token (form POST:
// grant_type=authorization_code, code, redirect_uri, code_verifier; a public app sends only its client_id), userinfo
// https://huggingface.co/oauth/userinfo; PKCE S256 only; grant types include refresh_token. The token answer (as
// huggingface.js reads it): access_token, token_type "bearer", expires_in (seconds), scope (space-separated, what was
// granted), id_token (with `openid`); refresh_token when Hugging Face gives one. Loopback `http://127.0.0.1/callback`
// is accepted on any port.

use common::{http, until};
use ovs_core::accounts::oauth;
use ovs_core::secrets::read_hf;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::time::Duration;

/// base64url without padding (RFC 4648 §5), written here independently of the core's.
fn b64url(bytes: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

fn s256(verifier: &str) -> String {
    b64url(&Sha256::digest(verifier.as_bytes()))
}

fn query_of(url: &str) -> HashMap<String, String> {
    form_urlencoded::parse(url.split_once('?').expect("a query").1.as_bytes())
        .into_owned()
        .collect()
}

fn form_of(form: &[(String, String)]) -> HashMap<String, String> {
    form.iter().cloned().collect()
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

const THIRTY_DAYS: u64 = 30 * 24 * 3600;

/// Hugging Face's token answer.
fn token_answer(access: &str, refresh: Option<&str>, scope: Option<&str>) -> Vec<u8> {
    let mut v = json!({
        "access_token": access, "token_type": "bearer", "expires_in": THIRTY_DAYS, "id_token": "eyJhbGciOiJSUzI1NiJ9.e30.sig"
    });
    if let Some(r) = refresh {
        v["refresh_token"] = json!(r);
    }
    if let Some(s) = scope {
        v["scope"] = json!(s);
    }
    serde_json::to_vec(&v).unwrap()
}

/// Starts a sign-in; returns the authorize URL's parameters and the loopback port.
async fn start_sign_in(core: &Core) -> (String, HashMap<String, String>, u16) {
    start_sign_in_with(core, json!({})).await
}

/// Starts a sign-in with this body (`{lang}`: the studio's language).
async fn start_sign_in_with(core: &Core, body: Value) -> (String, HashMap<String, String>, u16) {
    let r = core
        .api("POST", "/api/accounts/huggingface/sign-in", Some(body))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let url = r.json()["url"].as_str().unwrap().to_string();
    let q = query_of(&url);
    let port: u16 = q["redirect_uri"]
        .strip_prefix("http://127.0.0.1:")
        .unwrap()
        .strip_suffix("/callback")
        .unwrap()
        .parse()
        .unwrap();
    (url, q, port)
}

/// Plays the browser coming back from Hugging Face.
async fn callback(port: u16, query: &str) -> common::Resp {
    http(port, "GET", &format!("/callback?{query}"), &[], None).await
}

fn good_hub() -> Arc<FakeHub> {
    FakeHub::oauth(
        |_| Ok(whoami("read", None)),
        |url, form| {
            assert_eq!(url, "https://huggingface.co/oauth/token");
            assert_eq!(form_of(form)["grant_type"], "authorization_code");
            Ok(token_answer(
                "hf_oauth_secret",
                Some("refresh_secret"),
                Some("openid profile gated-repos"),
            ))
        },
    )
}

#[test]
fn the_pkce_challenge_is_s256_base64url() {
    // RFC 7636 Appendix B.
    let v = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    assert_eq!(
        oauth::challenge(v),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
    assert_eq!(s256(v), oauth::challenge(v));
}

#[test]
fn the_granted_scope_decides_gated_read() {
    assert!(oauth::scope_reads_gated(Some("openid profile gated-repos")));
    assert!(oauth::scope_reads_gated(Some("openid read-repos")));
    assert!(oauth::scope_reads_gated(Some("write-repos")));
    assert!(oauth::scope_reads_gated(Some("manage-repos openid")));
    assert!(!oauth::scope_reads_gated(Some("openid profile")));
    assert!(!oauth::scope_reads_gated(Some("request-gated-repos")));
    // RFC 6749 §5.1: no `scope` in the answer means the scope asked for was granted.
    assert!(oauth::scope_reads_gated(None));
}

#[tokio::test(flavor = "multi_thread")]
async fn sign_in_returns_an_authorize_url_with_pkce() {
    let hub = good_hub();
    let core = boot(hub.clone(), Arc::new(MemorySecrets::default())).await;
    let (url, q, port) = start_sign_in(&core).await;
    assert!(
        url.starts_with("https://huggingface.co/oauth/authorize?"),
        "{url}"
    );
    assert_eq!(q["response_type"], "code");
    assert_eq!(q["client_id"], "7581d88e-c6e3-4445-b226-c2d2989a36e4");
    assert_eq!(q["client_id"], oauth::HF_OAUTH_CLIENT_ID);
    assert_eq!(q["scope"], "openid profile gated-repos");
    assert_eq!(q["code_challenge_method"], "S256");
    assert_eq!(
        q["redirect_uri"],
        format!("http://127.0.0.1:{port}/callback")
    );
    assert!(q["state"].len() >= 22, "a random state: {}", q["state"]);
    // A 32-byte challenge, base64url without padding.
    assert_eq!(q["code_challenge"].len(), 43);
    assert!(
        q["code_challenge"]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    );
    assert!(hub.asked().is_empty() && hub.posted().is_empty());

    // The challenge is the S256 of the verifier the exchange sends.
    let page = callback(port, &format!("code=abc&state={}", q["state"])).await;
    assert_eq!(page.status, 200, "{}", page.text());
    let posted = hub.posted();
    assert_eq!(posted.len(), 1);
    let form = form_of(&posted[0].1);
    let verifier = &form["code_verifier"];
    assert_eq!(verifier.len(), 43, "32 random bytes, base64url");
    assert_eq!(s256(verifier), q["code_challenge"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_callback_stores_the_token_and_says_connected() {
    let hub = good_hub();
    let secrets = Arc::new(MemorySecrets::default());
    let core = boot(hub.clone(), secrets.clone()).await;
    let mut ev = core.events().await;
    let (_, q, port) = start_sign_in(&core).await;

    let before = now_ms();
    let page = callback(port, &format!("code=c0de&state={}", q["state"])).await;
    assert_eq!(page.status, 200);
    assert!(
        page.text()
            .contains("Return to Open VFX Studio — you can close this tab."),
        "{}",
        page.text()
    );
    assert!(
        page.header("content-type")
            .unwrap()
            .starts_with("text/html")
    );

    // The exchange: every field Hugging Face needs, and the same redirect_uri as the authorize URL.
    let posted = hub.posted();
    assert_eq!(posted[0].0, "https://huggingface.co/oauth/token");
    let form = form_of(&posted[0].1);
    assert_eq!(form["grant_type"], "authorization_code");
    assert_eq!(form["code"], "c0de");
    assert_eq!(form["redirect_uri"], q["redirect_uri"]);
    assert_eq!(form["client_id"], oauth::HF_OAUTH_CLIENT_ID);
    assert!(form.contains_key("code_verifier"));
    // Checked with whoami-v2.
    assert_eq!(
        hub.asked(),
        vec![(
            "https://huggingface.co/api/whoami-v2".to_string(),
            "hf_oauth_secret".to_string()
        )]
    );

    let e = ev.wait_for(|e| e["type"] == "account").await;
    assert_eq!(e["provider"], "huggingface");
    assert_eq!(e["signIn"], "connected");
    assert_eq!(e["account"]["connected"], true);
    assert_eq!(e["account"]["via"], "signIn");

    let got = core.get("/api/accounts/huggingface").await.json();
    assert_eq!(got["connected"], true);
    assert_eq!(got["via"], "signIn");
    assert_eq!(got["name"], "ada");
    assert_eq!(got["gatedRead"], true, "the scope granted has gated-repos");
    assert_eq!(got["expired"], false);
    assert_eq!(got["invalid"], false);

    let c = read_hf(secrets.as_ref()).unwrap();
    assert_eq!(c.token, "hf_oauth_secret");
    assert_eq!(c.refresh_token.as_deref(), Some("refresh_secret"));
    let at = c.expires_at.unwrap();
    assert!(
        at >= before + THIRTY_DAYS * 1000 && at <= now_ms() + THIRTY_DAYS * 1000,
        "expiresAt from expires_in"
    );

    // One valid callback: the listener is gone after it.
    until("the listener closes", || {
        std::net::TcpStream::connect(("127.0.0.1", port)).is_err()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_without_gated_repos_in_the_scope_says_so() {
    let hub = FakeHub::oauth(
        |_| Ok(whoami("read", None)),
        |_, _| Ok(token_answer("hf_oauth_x", None, Some("openid profile"))),
    );
    let core = boot(hub, Arc::new(MemorySecrets::default())).await;
    let (_, q, port) = start_sign_in(&core).await;
    callback(port, &format!("code=c&state={}", q["state"])).await;
    let got = core.get("/api/accounts/huggingface").await.json();
    assert_eq!(got["connected"], true);
    assert_eq!(got["gatedRead"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_state_is_refused_and_stores_nothing() {
    let hub = good_hub();
    let secrets = Arc::new(MemorySecrets::default());
    let core = boot(hub.clone(), secrets.clone()).await;
    let (_, q, port) = start_sign_in(&core).await;

    let page = callback(port, "code=evil&state=not-the-state").await;
    assert_eq!(page.status, 400);
    assert!(!page.text().contains("evil"));
    let page = callback(port, "code=evil").await;
    assert_eq!(page.status, 400);
    assert!(hub.posted().is_empty(), "no exchange for a wrong state");
    assert_eq!(secrets.get(HF_ACCOUNT), None);
    let wrong_path = http(port, "GET", "/favicon.ico", &[], None).await;
    assert_eq!(wrong_path.status, 404);

    // The real callback still works afterwards.
    let page = callback(port, &format!("code=good&state={}", q["state"])).await;
    assert_eq!(page.status, 200);
    assert_eq!(
        hf_token(secrets.as_ref()).as_deref(),
        Some("hf_oauth_secret")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_exchange_stores_nothing_and_says_why() {
    let hub = FakeHub::oauth(
        |_| Ok(whoami("read", None)),
        |_, _| Err(io::Error::other("400 Bad Request: invalid_grant")),
    );
    let secrets = Arc::new(MemorySecrets::default());
    let core = boot(hub.clone(), secrets.clone()).await;
    let mut ev = core.events().await;
    let (_, q, port) = start_sign_in(&core).await;
    let page = callback(port, &format!("code=c0de_x&state={}", q["state"])).await;
    assert!(
        page.text().contains("Return to Open VFX Studio"),
        "{}",
        page.text()
    );
    assert!(!page.text().contains("c0de_x"));
    let e = ev.wait_for(|e| e["type"] == "account").await;
    assert_eq!(e["signIn"], "failed");
    assert_eq!(e["error"]["code"], "SignInRefused");
    assert!(
        e["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Hugging Face"),
        "{e}"
    );
    assert_eq!(e["account"]["connected"], false);
    assert_eq!(secrets.get(HF_ACCOUNT), None);
    assert!(hub.asked().is_empty());

    // Unreachable is told apart from refused.
    let hub = FakeHub::oauth(
        |_| Ok(whoami("read", None)),
        |_, _| Err(io::Error::other("error sending request: dns error")),
    );
    let core = boot(hub, Arc::new(MemorySecrets::default())).await;
    let mut ev = core.events().await;
    let (_, q, port) = start_sign_in(&core).await;
    callback(port, &format!("code=c&state={}", q["state"])).await;
    let e = ev.wait_for(|e| e["type"] == "account").await;
    assert_eq!(e["signIn"], "failed");
    assert_eq!(e["error"]["code"], "HubUnreachable");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_denied_consent_says_so_and_stores_nothing() {
    let hub = good_hub();
    let secrets = Arc::new(MemorySecrets::default());
    let core = boot(hub.clone(), secrets.clone()).await;
    let mut ev = core.events().await;
    let (_, q, port) = start_sign_in(&core).await;
    let page = callback(port, &format!("error=access_denied&state={}", q["state"])).await;
    assert!(page.text().contains("Return to Open VFX Studio"));
    let e = ev.wait_for(|e| e["type"] == "account").await;
    assert_eq!(e["signIn"], "failed");
    assert_eq!(e["error"]["code"], "SignInDenied");
    assert!(hub.posted().is_empty());
    assert_eq!(secrets.get(HF_ACCOUNT), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn sign_in_names_from_userinfo_when_whoami_does_not_answer() {
    /// whoami-v2 times out; the OpenID userinfo answers (fields as huggingface.js's `UserInfo`).
    struct UrlHub;
    impl Fetch for UrlHub {
        fn get(&self, url: &str) -> io::Result<Vec<u8>> {
            Err(io::Error::other(format!("unexpected {url}")))
        }
        fn get_bearer(&self, url: &str, _: &str) -> io::Result<Vec<u8>> {
            match url {
                "https://huggingface.co/oauth/userinfo" => Ok(
                    br#"{"sub":"1","name":"Ada L","preferred_username":"ada","picture":"","profile":"","isPro":false}"#
                        .to_vec(),
                ),
                _ => Err(io::Error::other("timed out")),
            }
        }
        fn post_form(&self, _: &str, _: &[(&str, &str)]) -> io::Result<Vec<u8>> {
            Ok(token_answer("hf_oauth_x", None, None))
        }
    }
    let secrets = Arc::new(MemorySecrets::default());
    let core = Core::boot_with(Boot {
        fetch: Some(Arc::new(UrlHub)),
        secrets: Some(secrets.clone()),
        ..Default::default()
    })
    .await;
    let (_, q, port) = start_sign_in(&core).await;
    let page = callback(port, &format!("code=c&state={}", q["state"])).await;
    assert_eq!(page.status, 200, "{}", page.text());
    let got = core.get("/api/accounts/huggingface").await.json();
    assert_eq!(got["connected"], true);
    assert_eq!(got["name"], "ada", "the user name, as whoami's `name`");
    assert_eq!(got["gatedRead"], true, "no scope in the answer: as asked");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_sign_in_replaces_the_first() {
    let hub = good_hub();
    let secrets = Arc::new(MemorySecrets::default());
    let core = boot(hub.clone(), secrets.clone()).await;
    let (_, q1, port1) = start_sign_in(&core).await;
    let (_, q2, port2) = start_sign_in(&core).await;
    assert_ne!(q1["state"], q2["state"]);
    assert_ne!(q1["code_challenge"], q2["code_challenge"]);
    until("the first listener closes", || {
        std::net::TcpStream::connect(("127.0.0.1", port1)).is_err()
    })
    .await;
    let page = callback(port2, &format!("code=c&state={}", q2["state"])).await;
    assert_eq!(page.status, 200);
    assert_eq!(
        hf_token(secrets.as_ref()).as_deref(),
        Some("hf_oauth_secret")
    );
}

#[tokio::test(start_paused = true)]
async fn the_listener_gives_up_after_five_minutes() {
    let bus = ovs_core::events::EventBus::new();
    let mut rx = bus.subscribe();
    let secrets = Arc::new(MemorySecrets::default());
    let hub = good_hub();
    let t0 = tokio::time::Instant::now();
    let started = oauth::begin(oauth::SignInDeps {
        secrets: secrets.clone(),
        fetch: hub.clone(),
        bus,
        shutdown: tokio_util::sync::CancellationToken::new(),
        lang: oauth::PageLang::default(),
        connected: None,
    })
    .await
    .unwrap();
    assert_eq!(oauth::SIGN_IN_TIMEOUT, Duration::from_secs(5 * 60));
    tokio::time::sleep(Duration::from_secs(299)).await;
    assert!(!started.done.is_finished(), "still waiting at 4:59");
    let out = started.done.await.unwrap();
    assert_eq!(out, oauth::Outcome::TimedOut);
    let waited = t0.elapsed();
    assert!(
        waited >= Duration::from_secs(300) && waited < Duration::from_secs(301),
        "{waited:?}"
    );
    assert!(
        std::net::TcpStream::connect(("127.0.0.1", started.port)).is_err(),
        "the listener is closed"
    );
    let e: Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
    assert_eq!(e["type"], "account");
    assert_eq!(e["signIn"], "timedOut");
    assert_eq!(e["error"]["code"], "SignInTimedOut");
    assert_eq!(secrets.get(HF_ACCOUNT), None);
    assert!(hub.posted().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_listener_binds_loopback_only() {
    let core = boot(good_hub(), Arc::new(MemorySecrets::default())).await;
    let (_, _, port) = start_sign_in(&core).await;
    assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_ok());
    // Bound to 127.0.0.1 itself, not 0.0.0.0: another loopback address (Windows and Linux answer all of 127/8) does
    // not reach it, so neither does the LAN.
    let other = std::net::SocketAddr::from(([127, 0, 0, 2], port));
    assert!(
        std::net::TcpStream::connect_timeout(&other, Duration::from_secs(1)).is_err(),
        "the listener answers on 127.0.0.2"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_expired_token_renews_with_its_refresh_token() {
    let secrets = Arc::new(MemorySecrets::default());
    secrets
        .set(
            HF_ACCOUNT,
            r#"{"token":"hf_oauth_old","via":"signIn","expiresAt":1,"refreshToken":"r1","name":"ada","gatedRead":true}"#,
        )
        .unwrap();
    let hub = FakeHub::oauth(
        |_| Ok(whoami("read", None)),
        |_, _| {
            Ok(token_answer(
                "hf_oauth_new",
                Some("r2"),
                Some("openid profile gated-repos"),
            ))
        },
    );
    let core = boot(hub.clone(), secrets.clone()).await;

    // Offline, it reads as connected: it renews when used.
    let got = core.get("/api/accounts/huggingface").await.json();
    assert_eq!(got["connected"], true);
    assert_eq!(got["expired"], false);
    assert!(hub.posted().is_empty() && hub.asked().is_empty());

    let before = now_ms();
    let c = core
        .api("POST", "/api/accounts/huggingface/check", Some(json!({})))
        .await;
    assert_eq!(c.status, 200, "{}", c.text());
    assert_eq!(c.json()["connected"], true);
    assert_eq!(c.json()["expired"], false);
    let posted = hub.posted();
    assert_eq!(posted.len(), 1);
    assert_eq!(posted[0].0, "https://huggingface.co/oauth/token");
    let form = form_of(&posted[0].1);
    assert_eq!(form["grant_type"], "refresh_token");
    assert_eq!(form["refresh_token"], "r1");
    assert_eq!(form["client_id"], oauth::HF_OAUTH_CLIENT_ID);
    assert_eq!(hub.asked()[0].1, "hf_oauth_new", "checked with the new one");

    let c = read_hf(secrets.as_ref()).unwrap();
    assert_eq!(c.token, "hf_oauth_new");
    assert_eq!(c.refresh_token.as_deref(), Some("r2"));
    assert!(c.expires_at.unwrap() >= before + THIRTY_DAYS * 1000);

    // The token for a download is the fresh one, with no more network.
    assert_eq!(
        fresh(secrets.as_ref(), hub.as_ref()).as_deref(),
        Some("hf_oauth_new")
    );
    assert_eq!(hub.posted().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn fresh_hf_token_renews_silently() {
    let secrets = MemorySecrets::default();
    secrets
        .set(
            HF_ACCOUNT,
            r#"{"token":"hf_oauth_old","via":"signIn","expiresAt":1,"refreshToken":"r1","gatedRead":true}"#,
        )
        .unwrap();
    let hub = FakeHub::oauth(
        |_| Ok(whoami("read", None)),
        |_, _| Ok(token_answer("hf_oauth_new", None, None)),
    );
    assert_eq!(
        fresh(&secrets, hub.as_ref()).as_deref(),
        Some("hf_oauth_new")
    );
    let c = read_hf(&secrets).unwrap();
    assert_eq!(
        c.refresh_token.as_deref(),
        Some("r1"),
        "no new refresh token: the old one is kept"
    );
    assert_eq!(c.gated_read, Some(true), "no scope: as before");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_expired_token_without_refresh_reads_as_expired() {
    let secrets = Arc::new(MemorySecrets::default());
    secrets
        .set(
            HF_ACCOUNT,
            r#"{"token":"hf_oauth_old","via":"signIn","expiresAt":1,"name":"ada","gatedRead":true}"#,
        )
        .unwrap();
    let hub = good_hub();
    let core = boot(hub.clone(), secrets.clone()).await;
    let got = core.get("/api/accounts/huggingface").await.json();
    assert_eq!(got["connected"], false);
    assert_eq!(got["expired"], true);
    assert_eq!(got["via"], "signIn");
    let c = core
        .api("POST", "/api/accounts/huggingface/check", Some(json!({})))
        .await;
    assert_eq!(c.status, 200);
    assert_eq!(c.json()["connected"], false);
    assert_eq!(c.json()["expired"], true);
    assert!(hub.posted().is_empty() && hub.asked().is_empty());
    assert_eq!(fresh(secrets.as_ref(), hub.as_ref()), None);
    // A token that has not expired yet is used as it is.
    let later = now_ms() + 10 * 60_000;
    secrets
        .set(
            HF_ACCOUNT,
            &format!(r#"{{"token":"hf_oauth_ok","via":"signIn","expiresAt":{later}}}"#),
        )
        .unwrap();
    assert_eq!(
        fresh(secrets.as_ref(), hub.as_ref()).as_deref(),
        Some("hf_oauth_ok")
    );
    assert!(hub.posted().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_refresh_reads_as_expired() {
    let secrets = Arc::new(MemorySecrets::default());
    secrets
        .set(
            HF_ACCOUNT,
            r#"{"token":"hf_oauth_old","via":"signIn","expiresAt":1,"refreshToken":"r1"}"#,
        )
        .unwrap();
    let hub = FakeHub::oauth(
        |_| Ok(whoami("read", None)),
        |_, _| Err(io::Error::other("400 Bad Request: invalid_grant")),
    );
    let core = boot(hub.clone(), secrets.clone()).await;
    let c = core
        .api("POST", "/api/accounts/huggingface/check", Some(json!({})))
        .await;
    assert_eq!(c.status, 200, "{}", c.text());
    assert_eq!(c.json()["connected"], false);
    assert_eq!(c.json()["expired"], true);
    assert_eq!(read_hf(secrets.as_ref()).unwrap().refresh_token, None);
    assert_eq!(
        core.get("/api/accounts/huggingface").await.json()["expired"],
        true
    );

    // Unreachable while renewing: 502, the refresh token kept for later.
    secrets
        .set(
            HF_ACCOUNT,
            r#"{"token":"hf_oauth_old","via":"signIn","expiresAt":1,"refreshToken":"r1"}"#,
        )
        .unwrap();
    let hub = FakeHub::oauth(
        |_| Ok(whoami("read", None)),
        |_, _| Err(io::Error::other("dns error")),
    );
    let core = boot(hub, secrets.clone()).await;
    let c = core
        .api("POST", "/api/accounts/huggingface/check", Some(json!({})))
        .await;
    assert_eq!(c.status, 502);
    assert_eq!(
        read_hf(secrets.as_ref()).unwrap().refresh_token.as_deref(),
        Some("r1")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_token_is_in_no_answer_or_event() {
    let hub = FakeHub::oauth(
        |_| Ok(whoami("read", None)),
        |_, form| {
            if form_of(form)["grant_type"] == "refresh_token" {
                Ok(token_answer(
                    "hf_oauth_RENEWED",
                    Some("refresh_RENEWED"),
                    None,
                ))
            } else {
                Ok(token_answer(
                    "hf_oauth_SECRET",
                    Some("refresh_SECRET"),
                    Some("openid profile gated-repos"),
                ))
            }
        },
    );
    let secrets = Arc::new(MemorySecrets::default());
    let core = boot(hub.clone(), secrets.clone()).await;
    let mut ev = core.events().await;
    let mut seen = String::new();

    let r = core
        .api("POST", "/api/accounts/huggingface/sign-in", Some(json!({})))
        .await;
    seen.push_str(&r.text());
    let q = query_of(r.json()["url"].as_str().unwrap());
    let port: u16 = q["redirect_uri"]
        .trim_start_matches("http://127.0.0.1:")
        .trim_end_matches("/callback")
        .parse()
        .unwrap();
    let page = callback(port, &format!("code=code_SECRET&state={}", q["state"])).await;
    seen.push_str(&page.text());
    for (k, v) in &page.headers {
        seen.push_str(&format!("{k}: {v}\n"));
    }
    seen.push_str(&core.get("/api/accounts/huggingface").await.text());
    // Expire it, then renew through check.
    let mut c = read_hf(secrets.as_ref()).unwrap();
    c.expires_at = Some(1);
    ovs_core::secrets::write_hf(secrets.as_ref(), &c).unwrap();
    seen.push_str(
        &core
            .api("POST", "/api/accounts/huggingface/check", Some(json!({})))
            .await
            .text(),
    );
    seen.push_str(&ev.wait_for(|e| e["type"] == "account").await.to_string());
    for e in ev.collect(300).await {
        seen.push_str(&e.to_string());
    }
    let verifier = form_of(&hub.posted()[0].1)["code_verifier"].clone();
    for secret in [
        "hf_oauth_SECRET",
        "refresh_SECRET",
        "hf_oauth_RENEWED",
        "refresh_RENEWED",
        "code_SECRET",
        verifier.as_str(),
    ] {
        assert!(!seen.contains(secret), "{secret} leaked: {seen}");
    }
    assert!(seen.contains("\"connected\":true"), "{seen}");
}

// ---- Fix round 1: refresh handling ----

/// An entry whose sign-in token expired, renewable with `r1`.
const EXPIRED_R1: &str = r#"{"token":"hf_oauth_old","via":"signIn","expiresAt":1,"refreshToken":"r1","name":"ada","gatedRead":true}"#;

/// The token a download would use (`None`: no token, or a renewal that failed).
fn fresh(secrets: &dyn Secrets, fetch: &dyn Fetch) -> Option<String> {
    oauth::fresh_hf_token_result(secrets, fetch).ok().flatten()
}

/// A keychain that can be read but refuses to store.
struct ReadOnly(MemorySecrets);
impl Secrets for ReadOnly {
    fn get(&self, a: &str) -> Option<String> {
        self.0.get(a)
    }
    fn set(&self, _: &str, _: &str) -> io::Result<()> {
        Err(io::Error::other("keychain is locked"))
    }
    fn delete(&self, a: &str) -> io::Result<()> {
        self.0.delete(a)
    }
    fn hf_kept(&self) -> Option<&ovs_core::secrets::HfKept> {
        self.0.hf_kept()
    }
}

#[test]
fn a_renewal_that_cannot_be_saved_still_hands_over_the_new_token() {
    let inner = MemorySecrets::default();
    inner.set(HF_ACCOUNT, EXPIRED_R1).unwrap();
    let secrets = ReadOnly(inner);
    let hub = FakeHub::oauth(
        |_| Ok(whoami("read", None)),
        |_, _| Ok(token_answer("hf_oauth_new", None, None)),
    );
    assert_eq!(
        oauth::fresh_hf_token_result(&secrets, hub.as_ref()),
        Ok(Some("hf_oauth_new".to_string()))
    );
}

#[test]
fn a_refused_refresh_token_that_cannot_be_dropped_says_keychain() {
    let inner = MemorySecrets::default();
    inner.set(HF_ACCOUNT, EXPIRED_R1).unwrap();
    let secrets = ReadOnly(inner);
    let hub = FakeHub::oauth(
        |_| Ok(whoami("read", None)),
        |_, _| Err(io::Error::other("400 Bad Request: invalid_grant")),
    );
    let e = oauth::fresh_hf_token_result(&secrets, hub.as_ref()).unwrap_err();
    assert!(matches!(e, oauth::RenewError::Keychain(_)), "{e:?}");
    assert_eq!(e.code(), "Keychain");
    assert!(
        e.message().contains("Windows Credential Manager"),
        "{}",
        e.message()
    );
    assert!(e.message().contains("keychain is locked"));
    assert!(
        e.message()
            .ends_with("Try again; if it keeps failing, sign in again."),
        "{}",
        e.message()
    );
    let u = oauth::RenewError::Unreachable;
    assert_eq!(u.code(), "RenewFailed");
    assert_eq!(u.message(), oauth::RENEW_FAILED);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_400_and_401_on_refresh_drop_the_refresh_token() {
    for (status, drops) in [
        ("400 Bad Request: invalid_grant", true),
        ("401 Unauthorized: invalid_client", true),
        ("429 Too Many Requests", false),
        ("408 Request Timeout", false),
        ("403 Forbidden", false),
        ("500 Internal Server Error", false),
        ("503 Service Unavailable", false),
    ] {
        let secrets = Arc::new(MemorySecrets::default());
        secrets.set(HF_ACCOUNT, EXPIRED_R1).unwrap();
        let hub = FakeHub::oauth(
            |_| Ok(whoami("read", None)),
            move |_, _| Err(io::Error::other(status)),
        );
        assert_eq!(fresh(secrets.as_ref(), hub.as_ref()), None, "{status}");
        let kept = read_hf(secrets.as_ref()).unwrap().refresh_token;
        if drops {
            assert_eq!(kept, None, "{status} refuses the refresh token");
        } else {
            assert_eq!(kept.as_deref(), Some("r1"), "{status} is not a refusal");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rate_limited_refresh_keeps_the_account_connected() {
    let secrets = Arc::new(MemorySecrets::default());
    secrets.set(HF_ACCOUNT, EXPIRED_R1).unwrap();
    let hub = FakeHub::oauth(
        |_| Ok(whoami("read", None)),
        |_, _| Err(io::Error::other("429 Too Many Requests")),
    );
    let core = boot(hub.clone(), secrets.clone()).await;
    let c = core
        .api("POST", "/api/accounts/huggingface/check", Some(json!({})))
        .await;
    assert_eq!(c.status, 502, "{}", c.text());
    assert_eq!(c.json()["error"]["code"], "HubUnreachable");
    let got = core.get("/api/accounts/huggingface").await.json();
    assert_eq!(got["connected"], true, "renewal is retried later");
    assert_eq!(got["expired"], false);
    assert_eq!(
        read_hf(secrets.as_ref()).unwrap().refresh_token.as_deref(),
        Some("r1")
    );
}

/// A token endpoint that rotates refresh tokens: each refresh token works once (slowly), then is refused.
fn rotating_hub() -> Arc<FakeHub> {
    let current = Arc::new(Mutex::new(("r1".to_string(), 1u32)));
    FakeHub::oauth(
        |_| Ok(whoami("read", None)),
        move |_, form| {
            std::thread::sleep(Duration::from_millis(300));
            let sent = form_of(form)["refresh_token"].clone();
            let mut cur = current.lock().unwrap();
            if sent != cur.0 {
                return Err(io::Error::other("400 Bad Request: invalid_grant"));
            }
            cur.1 += 1;
            cur.0 = format!("r{}", cur.1);
            Ok(token_answer(
                &format!("hf_oauth_{}", cur.1),
                Some(&cur.0),
                None,
            ))
        },
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_renewals_make_one_token_request() {
    let secrets = Arc::new(MemorySecrets::default());
    secrets.set(HF_ACCOUNT, EXPIRED_R1).unwrap();
    let hub = rotating_hub();
    let tokens: Vec<Option<String>> = std::thread::scope(|s| {
        let a = s.spawn(|| fresh(secrets.as_ref(), hub.as_ref()));
        let b = s.spawn(|| fresh(secrets.as_ref(), hub.as_ref()));
        vec![a.join().unwrap(), b.join().unwrap()]
    });
    assert_eq!(hub.posted().len(), 1, "one renewal for both callers");
    assert_eq!(
        tokens,
        vec![
            Some("hf_oauth_2".to_string()),
            Some("hf_oauth_2".to_string())
        ]
    );
    let c = read_hf(secrets.as_ref()).unwrap();
    assert_eq!(c.token, "hf_oauth_2");
    assert_eq!(c.refresh_token.as_deref(), Some("r2"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_and_a_download_renew_once_between_them() {
    let secrets = Arc::new(MemorySecrets::default());
    secrets.set(HF_ACCOUNT, EXPIRED_R1).unwrap();
    let hub = rotating_hub();
    let core = boot(hub.clone(), secrets.clone()).await;
    let (s2, h2) = (secrets.clone(), hub.clone());
    let download = tokio::task::spawn_blocking(move || fresh(s2.as_ref(), h2.as_ref()));
    let c = core
        .api("POST", "/api/accounts/huggingface/check", Some(json!({})))
        .await;
    assert_eq!(c.status, 200, "{}", c.text());
    assert_eq!(c.json()["connected"], true);
    assert_eq!(download.await.unwrap().as_deref(), Some("hf_oauth_2"));
    assert_eq!(hub.posted().len(), 1);
    assert_eq!(
        read_hf(secrets.as_ref()).unwrap().refresh_token.as_deref(),
        Some("r2")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_does_not_overwrite_a_token_saved_meanwhile() {
    let release = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let r = release.clone();
    let hub = FakeHub::new(move |token| {
        if token == "hf_old" {
            // The check of the old token is slow, then refused.
            while !r.load(std::sync::atomic::Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
            refused("401")
        } else {
            Ok(whoami("read", None))
        }
    });
    let secrets = Arc::new(MemorySecrets::default());
    secrets
        .set(
            HF_ACCOUNT,
            r#"{"token":"hf_old","via":"token","name":"old"}"#,
        )
        .unwrap();
    let core = Arc::new(boot(hub.clone(), secrets.clone()).await);
    let c2 = core.clone();
    let check = tokio::spawn(async move {
        c2.api("POST", "/api/accounts/huggingface/check", Some(json!({})))
            .await
    });
    let h = hub.clone();
    until("the check asks about the old token", move || {
        h.asked().iter().any(|(_, t)| t == "hf_old")
    })
    .await;
    let put = core
        .api(
            "PUT",
            "/api/accounts/huggingface",
            Some(json!({ "token": "hf_new" })),
        )
        .await;
    assert_eq!(put.status, 200, "{}", put.text());
    release.store(true, std::sync::atomic::Ordering::SeqCst);
    let c = check.await.unwrap();
    assert_eq!(c.status, 200, "{}", c.text());
    let stored = read_hf(secrets.as_ref()).unwrap();
    assert_eq!(stored.token, "hf_new", "the new token wins");
    assert!(
        !stored.invalid,
        "the old token's refusal is not put on the new one"
    );
    assert_eq!(c.json()["invalid"], false, "answers the stored account");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_about_to_expire_is_renewed_early() {
    assert_eq!(ovs_core::secrets::EXPIRY_MARGIN_MS, 60_000);
    let secrets = Arc::new(MemorySecrets::default());
    let soon = now_ms() + 30_000;
    secrets
        .set(
            HF_ACCOUNT,
            &format!(
                r#"{{"token":"hf_oauth_soon","via":"signIn","expiresAt":{soon},"refreshToken":"r1"}}"#
            ),
        )
        .unwrap();
    let hub = rotating_hub();
    assert_eq!(
        fresh(secrets.as_ref(), hub.as_ref()).as_deref(),
        Some("hf_oauth_2"),
        "30 s left: renewed now"
    );
    // A check renews early too.
    let soon = now_ms() + 30_000;
    secrets
        .set(
            HF_ACCOUNT,
            &format!(
                r#"{{"token":"hf_oauth_2","via":"signIn","expiresAt":{soon},"refreshToken":"r2"}}"#
            ),
        )
        .unwrap();
    let core = boot(hub.clone(), secrets.clone()).await;
    let c = core
        .api("POST", "/api/accounts/huggingface/check", Some(json!({})))
        .await;
    assert_eq!(c.status, 200, "{}", c.text());
    assert_eq!(read_hf(secrets.as_ref()).unwrap().token, "hf_oauth_3");
    // Two minutes left: used as it is.
    let later = now_ms() + 120_000;
    secrets
        .set(
            HF_ACCOUNT,
            &format!(
                r#"{{"token":"hf_oauth_3","via":"signIn","expiresAt":{later},"refreshToken":"r3"}}"#
            ),
        )
        .unwrap();
    assert_eq!(
        fresh(secrets.as_ref(), hub.as_ref()).as_deref(),
        Some("hf_oauth_3")
    );
    assert_eq!(hub.posted().len(), 2);
}

// ---- The page the browser shows after Hugging Face ----

/// The policy the page is sent with: nothing runs, nothing loads from anywhere (images are data: URIs).
const PAGE_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src data:";

#[tokio::test(flavor = "multi_thread")]
async fn the_page_speaks_the_language_the_studio_asked_for() {
    let core = boot(good_hub(), Arc::new(MemorySecrets::default())).await;
    let (_, q, port) = start_sign_in_with(&core, json!({ "lang": "ko" })).await;
    let page = callback(port, &format!("code=c&state={}", q["state"])).await;
    assert_eq!(page.status, 200);
    let t = page.text();
    assert!(t.contains("<html lang=\"ko\">"), "{t}");
    assert!(t.contains("허깅페이스에 연결됐어요"), "{t}");
    assert!(t.contains("Open VFX Studio로 돌아가세요. 이 탭은 닫아도 돼요."));
    assert!(!t.contains("Connected to Hugging Face"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_sign_in_says_so_in_korean() {
    let hub = FakeHub::oauth(|_| Ok(whoami("read", None)), |_, _| refused("400"));
    let core = boot(hub, Arc::new(MemorySecrets::default())).await;
    let (_, q, port) = start_sign_in_with(&core, json!({ "lang": "ko" })).await;
    // A callback that is not this sign-in's: refused, in Korean too.
    let wrong = callback(port, "code=x&state=nope").await;
    assert_eq!(wrong.status, 400);
    assert!(
        wrong.text().contains("기다리던 로그인이 아니에요"),
        "{}",
        wrong.text()
    );
    let page = callback(port, &format!("code=c&state={}", q["state"])).await;
    assert_eq!(page.status, 400);
    assert!(
        page.text().contains("로그인을 마치지 못했어요"),
        "{}",
        page.text()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_known_language_the_page_is_english() {
    for body in [json!({}), json!({ "lang": "xx" }), json!({ "lang": 3 })] {
        let core = boot(good_hub(), Arc::new(MemorySecrets::default())).await;
        let (_, q, port) = start_sign_in_with(&core, body.clone()).await;
        let page = callback(port, &format!("code=c&state={}", q["state"])).await;
        let t = page.text();
        assert!(t.contains("<html lang=\"en\">"), "{body}: {t}");
        assert!(t.contains("Connected to Hugging Face"), "{body}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_page_runs_no_script_and_loads_nothing() {
    let core = boot(good_hub(), Arc::new(MemorySecrets::default())).await;
    let (_, q, port) = start_sign_in(&core).await;
    let page = callback(port, &format!("code=c&state={}", q["state"])).await;
    let csp = page.header("content-security-policy").unwrap();
    assert_eq!(csp, PAGE_CSP);
    assert!(!csp.contains("script"), "no script-src: {csp}");
    assert_eq!(page.header("cache-control").as_deref(), Some("no-store"));
    assert_eq!(
        page.header("referrer-policy").as_deref(),
        Some("no-referrer")
    );
    assert_eq!(
        page.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );
    let t = page.text();
    assert!(!t.to_ascii_lowercase().contains("<script"), "{t}");
    // Every picture is inline; nothing points at another address.
    let srcs: Vec<&str> = t.split("src=\"").skip(1).collect();
    assert_eq!(srcs.len(), 2, "the app mark and Hugging Face's logo");
    for s in srcs {
        assert!(s.starts_with("data:image/"), "{}", &s[..40.min(s.len())]);
    }
    assert!(!t.contains("url(") && !t.contains("href="), "{t}");
}

#[test]
fn each_page_has_its_title_and_line_in_every_language() {
    use oauth::{CallbackPage as P, PageLang as L};
    let mut said = std::collections::HashSet::new();
    for l in L::all() {
        for p in [P::Done, P::Failed, P::Refused, P::Taken, P::NotFound] {
            let html = oauth::callback_html(p, l);
            assert!(html.contains(&format!("<html lang=\"{}\">", l.tag())));
            let part = |a: &str, b: &str| {
                let at = html.find(a).unwrap() + a.len();
                html[at..at + html[at..].find(b).unwrap()].to_string()
            };
            let (title, line) = (part("<h1>", "</h1>"), part("<p>", "</p>"));
            assert!(
                line.contains("Open VFX Studio"),
                "{} {p:?}: {line}",
                l.tag()
            );
            assert!(!title.contains(['<', '&']) && !line.contains(['<', '&']));
            assert!(said.insert(title.clone()), "{title}: said twice");
            // Hugging Face's logo only where it signed the user in.
            assert_eq!(html.contains("data:image/svg+xml"), p == P::Done, "{title}");
        }
    }
    let html = oauth::callback_html(P::Taken, L::from_tag(Some("ko")));
    assert!(html.contains("<h1>이미 사용된 로그인이에요</h1><p>Open VFX Studio로 돌아가세요.</p>"));
}

/// The studio sends its language with the sign-in (`KNOWN` in tags.ts has more: only those with a dictionary count).
#[test]
fn every_language_of_the_studio_has_the_page() {
    let i18n = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/studio/src/i18n");
    let tags = std::fs::read_to_string(i18n.join("tags.ts")).unwrap();
    let mut studio: Vec<&str> = tags
        .split("{ id: '")
        .skip(1)
        .filter_map(|s| s.split('\'').next())
        .filter(|id| i18n.join(format!("{id}.ts")).is_file())
        .collect();
    let mut page: Vec<&str> = oauth::PageLang::all().iter().map(|l| l.tag()).collect();
    studio.sort();
    page.sort();
    assert_eq!(page, studio);
}

/// A token endpoint that rotates refresh tokens and issues tokens that are already due again (so every call renews).
fn rotating_short_lived_hub() -> Arc<FakeHub> {
    let current = Arc::new(Mutex::new(("r1".to_string(), 1u32)));
    FakeHub::oauth(
        |_| Ok(whoami("read", None)),
        move |_, form| {
            let sent = form_of(form)["refresh_token"].clone();
            let mut cur = current.lock().unwrap();
            if sent != cur.0 {
                return Err(io::Error::other("400 Bad Request: invalid_grant"));
            }
            cur.1 += 1;
            cur.0 = format!("r{}", cur.1);
            Ok(serde_json::to_vec(&json!({
                "access_token": format!("hf_oauth_{}", cur.1), "token_type": "bearer", "expires_in": 10,
                "refresh_token": cur.0, "id_token": "eyJhbGciOiJSUzI1NiJ9.e30.sig"
            }))
            .unwrap())
        },
    )
}

#[test]
fn a_renewal_the_keychain_refused_is_kept_for_the_next_one() {
    let inner = MemorySecrets::default();
    inner
        .set(HF_ACCOUNT, &EXPIRED_R1.replace("ada", "kept-twice"))
        .unwrap();
    let secrets = ReadOnly(inner);
    let hub = rotating_short_lived_hub();
    assert_eq!(fresh(&secrets, hub.as_ref()).as_deref(), None, "10 s: due");
    // The second renewal sends the new refresh token (r2), not the stale stored r1 that was spent.
    let first = oauth::current(&secrets, hub.as_ref()).unwrap().unwrap();
    assert_eq!((first.0.token.as_str(), first.1), ("hf_oauth_3", false));
    let second = oauth::current(&secrets, hub.as_ref()).unwrap().unwrap();
    assert_eq!((second.0.token.as_str(), second.1), ("hf_oauth_4", false));
    assert_eq!(hub.posted().len(), 3);
    assert!(
        read_hf(&secrets)
            .unwrap()
            .refresh_token
            .as_deref()
            .is_some_and(|r| r == "r1"),
        "the keychain was never written"
    );
}

#[test]
fn a_kept_renewal_is_saved_when_the_keychain_takes_it_again() {
    struct Flaky(MemorySecrets, std::sync::atomic::AtomicBool);
    impl Secrets for Flaky {
        fn get(&self, a: &str) -> Option<String> {
            self.0.get(a)
        }
        fn set(&self, a: &str, v: &str) -> io::Result<()> {
            if self.1.load(std::sync::atomic::Ordering::SeqCst) {
                Err(io::Error::other("keychain is locked"))
            } else {
                self.0.set(a, v)
            }
        }
        fn delete(&self, a: &str) -> io::Result<()> {
            self.0.delete(a)
        }
        fn hf_kept(&self) -> Option<&ovs_core::secrets::HfKept> {
            self.0.hf_kept()
        }
    }
    let secrets = Flaky(
        MemorySecrets::default(),
        std::sync::atomic::AtomicBool::new(true),
    );
    secrets
        .0
        .set(HF_ACCOUNT, &EXPIRED_R1.replace("ada", "flaky"))
        .unwrap();
    let hub = FakeHub::oauth(
        |_| Ok(whoami("read", None)),
        |_, _| Ok(token_answer("hf_oauth_new", Some("r2"), None)),
    );
    let (c, saved) = oauth::current(&secrets, hub.as_ref()).unwrap().unwrap();
    assert_eq!((c.token.as_str(), saved), ("hf_oauth_new", false));
    secrets.1.store(false, std::sync::atomic::Ordering::SeqCst);
    // A later read retries the write (no new request: the kept token is still good).
    let (c, saved) = oauth::current(&secrets, hub.as_ref()).unwrap().unwrap();
    assert_eq!((c.token.as_str(), saved), ("hf_oauth_new", true));
    assert_eq!(hub.posted().len(), 1);
    assert_eq!(read_hf(&secrets).unwrap().token, "hf_oauth_new");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_says_keychain_when_the_renewed_sign_in_could_not_be_saved() {
    let inner = MemorySecrets::default();
    inner
        .set(HF_ACCOUNT, &EXPIRED_R1.replace("ada", "check-says"))
        .unwrap();
    let secrets = Arc::new(ReadOnly(inner));
    let hub = FakeHub::oauth(
        |_| Ok(whoami("read", None)),
        |_, _| Ok(token_answer("hf_oauth_new", Some("r2"), None)),
    );
    let core = boot(hub.clone(), secrets.clone()).await;
    let c = core
        .api("POST", "/api/accounts/huggingface/check", Some(json!({})))
        .await;
    assert_eq!(c.status, 500, "{}", c.text());
    assert_eq!(c.json()["error"]["code"], "Keychain");
    let m = c.json()["error"]["message"].as_str().unwrap().to_string();
    assert!(m.contains("Windows Credential Manager"), "{m}");
    assert!(!m.contains("token could not"), "{m}");
    // Downloads still use the renewed token.
    assert_eq!(
        fresh(secrets.as_ref(), hub.as_ref()).as_deref(),
        Some("hf_oauth_new")
    );
}

#[test]
fn a_changed_entry_drops_a_kept_renewal() {
    let inner = MemorySecrets::default();
    inner
        .set(HF_ACCOUNT, &EXPIRED_R1.replace("ada", "forgets"))
        .unwrap();
    let secrets = ReadOnly(inner);
    let hub = renews_once_hub();
    assert!(oauth::current(&secrets, hub.as_ref()).unwrap().is_some());
    assert!(ovs_core::secrets::hf_unsaved(&secrets));
    // Another process signs in: the kept renewal is older.
    secrets
        .0
        .set(HF_ACCOUNT, r#"{"token":"hf_elsewhere","via":"token"}"#)
        .unwrap();
    assert_eq!(in_use(&secrets).as_deref(), Some("hf_elsewhere"));
    assert!(!ovs_core::secrets::hf_unsaved(&secrets));
}

// ---- Fix round 3: the kept renewal belongs to its store; a failed read keeps it ----

/// A keychain whose writes are refused while `refuse_writes` is set and whose reads fail (`None`) while `fail_reads`
/// is set.
struct Moody {
    inner: MemorySecrets,
    refuse_writes: std::sync::atomic::AtomicBool,
    fail_reads: Arc<std::sync::atomic::AtomicBool>,
}
impl Moody {
    fn new(entry: &str) -> Moody {
        let inner = MemorySecrets::default();
        inner.set(HF_ACCOUNT, entry).unwrap();
        Moody {
            inner,
            refuse_writes: std::sync::atomic::AtomicBool::new(true),
            fail_reads: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }
    fn fail_reads(&self, on: bool) {
        self.fail_reads
            .store(on, std::sync::atomic::Ordering::SeqCst);
    }
}
impl Secrets for Moody {
    fn get(&self, a: &str) -> Option<String> {
        if self.fail_reads.load(std::sync::atomic::Ordering::SeqCst) {
            None
        } else {
            self.inner.get(a)
        }
    }
    fn set(&self, a: &str, v: &str) -> io::Result<()> {
        if self.refuse_writes.load(std::sync::atomic::Ordering::SeqCst) {
            Err(io::Error::other("keychain is locked"))
        } else {
            self.inner.set(a, v)
        }
    }
    fn delete(&self, a: &str) -> io::Result<()> {
        self.inner.delete(a)
    }
    fn hf_kept(&self) -> Option<&ovs_core::secrets::HfKept> {
        self.inner.hf_kept()
    }
}

#[test]
fn every_keychain_store_shares_one_kept_slot_and_each_memory_store_has_its_own() {
    use ovs_core::secrets::KeychainSecrets;
    // Only the slots are compared: the OS keychain is not touched.
    let (a, b) = (KeychainSecrets, KeychainSecrets);
    assert!(std::ptr::eq(a.hf_kept().unwrap(), b.hf_kept().unwrap()));
    let (m, n) = (MemorySecrets::default(), MemorySecrets::default());
    assert!(!std::ptr::eq(m.hf_kept().unwrap(), n.hf_kept().unwrap()));
}

/// A token endpoint that renews to `hf_oauth_new` (refresh token `r2`), for 30 days.
fn renews_once_hub() -> Arc<FakeHub> {
    FakeHub::oauth(
        |_| Ok(whoami("read", None)),
        |_, _| Ok(token_answer("hf_oauth_new", Some("r2"), None)),
    )
}

/// The token in use (the kept renewal, else the stored entry's).
fn in_use(secrets: &dyn Secrets) -> Option<String> {
    ovs_core::secrets::read_hf_now(secrets).map(|c| c.token)
}

#[test]
fn a_kept_renewal_stays_with_its_store_not_one_at_the_same_address() {
    let hub = renews_once_hub();
    let entry = EXPIRED_R1.replace("ada", "same-address");
    let store = || {
        let inner = MemorySecrets::default();
        inner.set(HF_ACCOUNT, &entry).unwrap();
        Box::new(ReadOnly(inner))
    };
    for _ in 0..20 {
        let old = store();
        assert!(
            oauth::current(old.as_ref(), hub.as_ref())
                .unwrap()
                .is_some()
        );
        assert!(ovs_core::secrets::hf_unsaved(old.as_ref()));
        drop(old);
        // Often at the address the dropped one had, with the same entry.
        let new = store();
        assert!(!ovs_core::secrets::hf_unsaved(new.as_ref()));
        assert_eq!(in_use(new.as_ref()).as_deref(), Some("hf_oauth_old"));
    }
}

#[test]
fn a_failed_keychain_read_keeps_the_kept_renewal() {
    let secrets = Moody::new(&EXPIRED_R1.replace("ada", "unreadable"));
    let hub = renews_once_hub();
    let (c, saved) = oauth::current(&secrets, hub.as_ref()).unwrap().unwrap();
    assert_eq!((c.token.as_str(), saved), ("hf_oauth_new", false));
    secrets.fail_reads(true);
    assert_eq!(in_use(&secrets).as_deref(), Some("hf_oauth_new"));
    // A download meanwhile uses it (and retries the write, refused again).
    assert_eq!(
        fresh(&secrets, hub.as_ref()).as_deref(),
        Some("hf_oauth_new")
    );
    secrets.fail_reads(false);
    assert_eq!(in_use(&secrets).as_deref(), Some("hf_oauth_new"));
    assert!(ovs_core::secrets::hf_unsaved(&secrets));
    assert_eq!(
        hub.posted().len(),
        1,
        "never renewed again with the spent r1"
    );
}

#[test]
fn a_failed_keychain_read_while_saving_keeps_the_kept_renewal() {
    let secrets = Moody::new(&EXPIRED_R1.replace("ada", "unreadable-saving"));
    // The keychain stops answering reads while the token request is out, so the refused write cannot read the entry
    // it replaces.
    let fail = secrets.fail_reads.clone();
    let hub = FakeHub::oauth(
        |_| Ok(whoami("read", None)),
        move |_, _| {
            fail.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(token_answer("hf_oauth_new", Some("r2"), None))
        },
    );
    let (c, saved) = oauth::current(&secrets, hub.as_ref()).unwrap().unwrap();
    assert_eq!((c.token.as_str(), saved), ("hf_oauth_new", false));
    secrets.fail_reads(false);
    assert_eq!(in_use(&secrets).as_deref(), Some("hf_oauth_new"));
    assert_eq!(
        fresh(&secrets, hub.as_ref()).as_deref(),
        Some("hf_oauth_new")
    );
    assert_eq!(
        hub.posted().len(),
        1,
        "never renewed again with the spent r1"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn disconnecting_forgets_a_kept_renewal() {
    let secrets = Arc::new(Moody::new(&EXPIRED_R1.replace("ada", "disconnects")));
    let hub = renews_once_hub();
    let core = boot(hub.clone(), secrets.clone()).await;
    let (s, h) = (secrets.clone(), hub.clone());
    tokio::task::spawn_blocking(move || oauth::current(s.as_ref(), h.as_ref()))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(ovs_core::secrets::hf_unsaved(secrets.as_ref()));
    let r = core.api("DELETE", "/api/accounts/huggingface", None).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(!ovs_core::secrets::hf_unsaved(secrets.as_ref()));
    assert_eq!(
        core.get("/api/accounts/huggingface").await.json()["connected"],
        false
    );
    assert_eq!(in_use(secrets.as_ref()), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_token_forgets_a_kept_renewal() {
    let secrets = Arc::new(Moody::new(&EXPIRED_R1.replace("ada", "new-token")));
    let hub = renews_once_hub();
    let core = boot(hub.clone(), secrets.clone()).await;
    let (s, h) = (secrets.clone(), hub.clone());
    tokio::task::spawn_blocking(move || oauth::current(s.as_ref(), h.as_ref()))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(ovs_core::secrets::hf_unsaved(secrets.as_ref()));
    secrets
        .refuse_writes
        .store(false, std::sync::atomic::Ordering::SeqCst);
    let r = core
        .api(
            "PUT",
            "/api/accounts/huggingface",
            Some(json!({"token": "hf_pasted"})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(!ovs_core::secrets::hf_unsaved(secrets.as_ref()));
    assert_eq!(in_use(secrets.as_ref()).as_deref(), Some("hf_pasted"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_that_connects_says_so_before_the_event() {
    // The core forgets what an earlier account read (inspections of gated repositories) through this.
    let bus = ovs_core::events::EventBus::new();
    let mut rx = bus.subscribe();
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = calls.clone();
    let started = oauth::begin(oauth::SignInDeps {
        secrets: Arc::new(MemorySecrets::default()),
        fetch: good_hub(),
        bus,
        shutdown: tokio_util::sync::CancellationToken::new(),
        lang: oauth::PageLang::default(),
        connected: Some(Arc::new(move || {
            seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        })),
    })
    .await
    .unwrap();
    let state = query_of(&started.url)["state"].clone();
    let wrong = callback(started.port, "code=c0de&state=wrong").await;
    assert_eq!(wrong.status, 400);
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(
        callback(started.port, &format!("code=c0de&state={state}"))
            .await
            .status,
        200
    );
    assert_eq!(started.done.await.unwrap(), oauth::Outcome::Connected);
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    let e: Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
    assert_eq!(
        (e["type"].as_str(), e["signIn"].as_str()),
        (Some("account"), Some("connected"))
    );
}
