//! P34: request-body and empty-path edge cases answer exactly what the TS (Fastify) core answers. Every expected
//! status and body below was recorded from `node packages/cli/bin/ovs.mjs core --headless` (see task-12-report.md,
//! "Pre-review fixes").
use crate::common;

use common::*;
use serde_json::{Value, json};

const LIMIT: usize = 64 * 1024 * 1024;

fn err(code: &str, message: &str) -> Value {
    json!({ "error": { "code": code, "message": message } })
}

const INVALID_JSON: &str = "Body is not valid JSON but content-type is set to 'application/json'";
const EMPTY_JSON: &str = "Body cannot be empty when content-type is set to 'application/json'";

async fn post(core: &Core, path: &str, ctype: Option<&str>, body: &[u8]) -> Resp {
    let bearer = format!("Bearer {}", core.token);
    let len = body.len().to_string();
    let mut h: Vec<(&str, &str)> = vec![("authorization", &bearer), ("content-length", &len)];
    if let Some(c) = ctype {
        h.push(("content-type", c));
    }
    http_raw(core.port, "POST", path, &h, body).await
}

#[tokio::test(flavor = "multi_thread")]
async fn json_bodies_malformed_empty_or_poisoned_are_400_with_fastifys_messages() {
    let core = Core::boot().await;
    let j = Some("application/json");
    let r = post(&core, "/api/ops", j, b"{nope").await;
    assert_eq!((r.status, r.json()), (400, err("Invalid", INVALID_JSON)));
    let r = post(&core, "/api/ops", j, b"").await;
    assert_eq!((r.status, r.json()), (400, err("Invalid", EMPTY_JSON)));
    let r = post(&core, "/api/ops", j, b"   ").await;
    assert_eq!((r.status, r.json()), (400, err("Invalid", INVALID_JSON)));
    for poisoned in [
        r#"{"__proto__":{"x":1}}"#,
        r#"{"a":{"__proto__":1}}"#,
        r#"{"constructor":{"prototype":{"x":1}}}"#,
        r#"{"a":{"constructor":{"prototype":1}}}"#,
    ] {
        let r = post(&core, "/api/ops", j, poisoned.as_bytes()).await;
        assert_eq!(
            (r.status, r.json()),
            (400, err("Invalid", INVALID_JSON)),
            "{poisoned}"
        );
    }
    // Not poisoning: validated normally.
    let r = post(&core, "/api/ops", j, br#"{"constructor":1}"#).await;
    assert_eq!(
        (r.status, r.json()),
        (400, err("Invalid", "actor: Required"))
    );
    for ct in ["Application/JSON", "application/json; charset=utf-8"] {
        let r = post(&core, "/api/ops", Some(ct), b"{}").await;
        assert_eq!(
            (r.status, r.json()),
            (400, err("Invalid", "actor: Required")),
            "{ct}"
        );
    }
    let r = post(&core, "/api/ops", j, b"null").await;
    assert_eq!(
        (r.status, r.json()),
        (400, err("Invalid", "actor: Required"))
    );
    let r = post(&core, "/api/ops", j, b"[1]").await;
    assert_eq!(
        (r.status, r.json()),
        (400, err("Invalid", "body: Expected object, received array"))
    );
    let r = post(&core, "/api/ops", j, b"5").await;
    assert_eq!(
        (r.status, r.json()),
        (
            400,
            err("Invalid", "body: Expected object, received number")
        )
    );
    // A route whose handler reads no body still parses it (Fastify parses before the handler).
    let r = post(&core, "/api/jobs/x/cancel", j, b"{no").await;
    assert_eq!((r.status, r.json()), (400, err("Invalid", INVALID_JSON)));
}

#[tokio::test(flavor = "multi_thread")]
async fn text_plain_is_a_string_body_and_other_types_are_415() {
    let core = Core::boot().await;
    for (ct, body) in [
        ("text/plain", &b"{\"a\":1}"[..]),
        ("text/plain", b""),
        ("text/plain; charset=utf-8", b"hi"),
    ] {
        let r = post(&core, "/api/ops", Some(ct), body).await;
        assert_eq!(
            (r.status, r.json()),
            (
                400,
                err("Invalid", "body: Expected object, received string")
            ),
            "{ct}"
        );
    }
    let unsupported = err("Invalid", "Unsupported Media Type");
    for (ct, body) in [
        (Some("application/x-www-form-urlencoded"), &b"a=1"[..]),
        (Some("application/x-www-form-urlencoded"), b""),
        (Some("application/vnd.api+json"), b"{}"),
        (None, b"{\"a\":1}"),
    ] {
        let r = post(&core, "/api/ops", ct, body).await;
        assert_eq!((r.status, r.json()), (415, unsupported.clone()), "{ct:?}");
    }
    let r = post(
        &core,
        "/api/jobs/x/cancel",
        Some("application/x-www-form-urlencoded"),
        b"a=1",
    )
    .await;
    assert_eq!((r.status, r.json()), (415, unsupported));
    // No content type and no body: the handler runs with `{}`.
    let r = post(&core, "/api/jobs/x/cancel", None, b"").await;
    assert_eq!(
        (r.status, r.json()),
        (404, err("NotFound", "job x not found"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn delete_bodies_are_parsed_and_get_bodies_ignored() {
    let core = Core::boot().await;
    let bearer = format!("Bearer {}", core.token);
    let r = http_raw(
        core.port,
        "DELETE",
        "/api/locks/x",
        &[("authorization", &bearer)],
        b"",
    )
    .await;
    assert_eq!(
        (r.status, r.json()),
        (400, err("Invalid", "actor: Required"))
    );
    let h = [
        ("authorization", bearer.as_str()),
        ("content-type", "application/json"),
        ("content-length", "3"),
    ];
    let r = http_raw(core.port, "DELETE", "/api/locks/x", &h, b"{no").await;
    assert_eq!((r.status, r.json()), (400, err("Invalid", INVALID_JSON)));
    let r = http_raw(core.port, "GET", "/api/health", &h, b"{no").await;
    assert_eq!(r.status, 200);
    let h = [
        ("authorization", bearer.as_str()),
        ("content-type", "application/x-www-form-urlencoded"),
        ("content-length", "3"),
    ];
    assert_eq!(
        http_raw(core.port, "GET", "/api/health", &h, b"a=1")
            .await
            .status,
        200
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn bodies_over_64_mb_are_413_after_the_token_check_and_the_type_check() {
    let core = Core::boot().await;
    let too_large = err("Invalid", "Request body is too large");
    let big = vec![b' '; LIMIT + 1];
    // Declared length over the limit.
    for ct in ["application/json", "text/plain"] {
        let r = post(&core, "/api/ops", Some(ct), &big).await;
        assert_eq!((r.status, r.json()), (413, too_large.clone()), "{ct}");
    }
    // The type check comes first (415), the token check before both (401).
    let r = post(
        &core,
        "/api/ops",
        Some("application/x-www-form-urlencoded"),
        &big,
    )
    .await;
    assert_eq!(r.status, 415);
    let len = big.len().to_string();
    let h = [
        ("content-type", "application/json"),
        ("content-length", len.as_str()),
    ];
    let r = http_raw(core.port, "POST", "/api/ops", &h, &big).await;
    assert_eq!(
        (r.status, r.json()),
        (401, err("Unauthorized", "missing or bad token"))
    );
    // Chunked, no declared length: counted while reading.
    let bearer = format!("Bearer {}", core.token);
    let mut chunked = format!("{:x}\r\n", big.len()).into_bytes();
    chunked.extend_from_slice(&big);
    chunked.extend_from_slice(b"\r\n0\r\n\r\n");
    let h = [
        ("authorization", bearer.as_str()),
        ("content-type", "application/json"),
        ("transfer-encoding", "chunked"),
    ];
    let r = http_raw(core.port, "POST", "/api/ops", &h, &chunked).await;
    assert_eq!((r.status, r.json()), (413, too_large));
}

#[tokio::test(flavor = "multi_thread")]
async fn empty_assets_and_media_paths_answer_like_fastifys_wildcard_routes() {
    let core = Core::boot().await;
    // /assets/ is the public /assets/* route with an empty rest: 404 text.
    let r = core.raw("GET", "/assets/", &[], None).await;
    assert_eq!(r.status, 404);
    assert_eq!(r.header("content-type").as_deref(), Some("text/plain"));
    assert_eq!(r.text(), "not found");
    // /media/ is /media/*: the media token applies, then NoProject (no project) or 404 (the project folder).
    let mt = format!("/media/?mt={}", core.media_token);
    let r = core.raw("GET", &mt, &[], None).await;
    assert_eq!(
        (r.status, r.json()),
        (400, err("NoProject", "no project is open"))
    );
    assert!(r.header("set-cookie").unwrap().starts_with("ovs_media="));
    assert_eq!(
        r.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );
    assert_eq!(
        r.header("access-control-allow-origin").as_deref(),
        Some("*")
    );
    let r = core.raw("GET", "/media/", &[], None).await;
    assert_eq!(
        (r.status, r.json()),
        (401, err("Unauthorized", "missing or bad token"))
    );
    assert_eq!(
        r.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );
    core.with_project().await;
    let r = core.raw("GET", &mt, &[], None).await;
    assert_eq!(
        (r.status, r.json()),
        (404, err("NotFound", "file not found"))
    );
    // Without the trailing slash there is no route: 401.
    for p in ["/assets", "/media"] {
        let r = core
            .raw("GET", &format!("{p}?mt={}", core.media_token), &[], None)
            .await;
        assert_eq!(
            (r.status, r.json()),
            (401, err("Unauthorized", "missing or bad token")),
            "{p}"
        );
    }
}
