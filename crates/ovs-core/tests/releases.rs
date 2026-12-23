//! Files a model's makers publish in a GitHub release (Open-VFX-Studio-dev specs/2026-12-23-model-connections-design.md):
//! where they may come from, that nothing but the file of the entry's SHA-256 gets its name, and that they move, are
//! counted and go like every other download.
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ovs_core::agent_install::{Fetch, HttpFetch};
use ovs_core::models::{agent, checked, release};
use serde_json::{Value, json};

use crate::agent_models;
use crate::collection::{Site, card, entry, install, refresh, remove, start};
use crate::common::Tmp;
use crate::model_move::moved;
use crate::models::{Setup, sha};

const NET: &[u8] = b"the weights of the makers";
const AT: &str = "/acme/net/releases/download/v1.2/net.pth";

fn address() -> String {
    format!("https://github.com{AT}")
}

/// An entry whose only file is in a release; `over` changes that file.
fn with_release(id: &str, over: Value) -> Vec<(&'static str, String)> {
    let mut f = json!({"url": address(), "size": NET.len(), "sha256": sha(NET)});
    for (k, v) in over.as_object().unwrap() {
        f[k] = v.clone();
    }
    entry(
        id,
        json!({"files": [], "releases": [f], "builds": {"cuda": {"state": "not-tried"}, "cpu": {"state": "not-tried"}}}),
    )
}

/// The list with `entries`, and the release's file as `bytes`.
async fn listed(entries: &[Vec<(&str, String)>], bytes: &[u8]) -> (Setup, Arc<Site>) {
    let (s, site) = start().await;
    site.publish("20", entries, json!({}));
    site.put(AT, bytes);
    refresh(&s).await.unwrap();
    (s, site)
}

fn file(s: &Setup) -> std::path::PathBuf {
    s.models
        .paths
        .downloads()
        .files
        .join(sha(NET))
        .join("net.pth")
}

async fn takes(s: &Setup, id: &str) -> Value {
    install(s, id, json!({"untried": true})).await
}

// ---------------------------------------------------------------------------------------------------------------------
// Where it may come from
// ---------------------------------------------------------------------------------------------------------------------

#[test]
fn only_a_release_of_github_over_https_is_an_address() {
    let of = |url: &str| release::ReleaseFile {
        url: url.into(),
        size: 1,
        sha256: sha(NET),
    };
    let good = of(&address());
    assert_eq!(good.name(), "net.pth");
    assert_eq!(
        good.page().as_deref(),
        Some("https://github.com/acme/net/releases/tag/v1.2")
    );
    release::check(&[good]).unwrap();
    for url in [
        "http://github.com/acme/net/releases/download/v1.2/net.pth",
        "https://example.com/acme/net/releases/download/v1.2/net.pth",
        "https://github.com.example.com/acme/net/releases/download/v1.2/net.pth",
        "https://github.com@example.com/acme/net/releases/download/v1.2/net.pth",
        "https://github.com:8443/acme/net/releases/download/v1.2/net.pth",
        "https://raw.githubusercontent.com/acme/net/main/net.pth",
        "https://github.com/acme/net/raw/main/net.pth",
        "https://github.com/acme/net/releases/latest/download/net.pth",
        "https://github.com/acme/net/releases/download/v1.2/../net.pth",
        "https://github.com/acme/net/releases/download/v1.2/..",
        "https://github.com/acme/net/releases/download/v1.2/a%2Fnet.pth",
        "https://github.com/acme/net/releases/download/v1.2/net.pth?x=1",
        "https://github.com/acme/net/releases/download/v1.2/net.pth#x",
        "https://github.com/acme/net/releases/download/v1.2/a\\net.pth",
        "https://github.com/acme/net/releases/download/v1.2/",
    ] {
        assert!(release::check(&[of(url)]).is_err(), "{url}");
    }
    for (size, sha256) in [
        (0, sha(NET)),
        (1, String::new()),
        (1, "ab".into()),
        (1, sha(NET).to_uppercase()),
    ] {
        let f = release::ReleaseFile {
            url: address(),
            size,
            sha256,
        };
        assert!(release::check(&[f]).is_err());
    }
    // Two files of one name could not be told apart by the adapter.
    assert!(release::check(&[of(&address()), of(&address())]).is_err());
}

#[test]
fn github_may_send_the_download_to_its_own_store_only() {
    for (hop, url, may) in [
        (
            0,
            "https://github.com/acme/net/releases/download/v1.2/net.pth",
            true,
        ),
        (0, "https://release-assets.githubusercontent.com/x", false),
        (
            1,
            "https://release-assets.githubusercontent.com/github-production-release-asset/1?sig=a",
            true,
        ),
        (1, "http://release-assets.githubusercontent.com/x", false),
        (
            1,
            "https://release-assets.githubusercontent.com:444/x",
            false,
        ),
        (
            1,
            "https://release-assets.githubusercontent.com.example.com/x",
            false,
        ),
        (
            1,
            "https://release-assets.githubusercontent.com@example.com/x",
            false,
        ),
        (1, "https://github.com/acme/other", false),
        (1, "https://example.com/net.pth", false),
    ] {
        assert_eq!(release::may(hop, url), may, "{hop} {url}");
    }
}

/// A server on this PC that answers each request with `answer`, and how many it got.
fn serve(answer: Vec<u8>) -> (String, Arc<AtomicUsize>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    let asked = Arc::new(AtomicUsize::new(0));
    let n = asked.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s: TcpStream = s.unwrap();
            n.fetch_add(1, Ordering::SeqCst);
            let mut head = [0; 2048];
            let _ = s.read(&mut head);
            let _ = s.write_all(&answer);
        }
    });
    (at, asked)
}

fn body(b: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        b.len()
    )
    .into_bytes();
    out.extend(b);
    out
}

fn sends_to(url: &str) -> Vec<u8> {
    format!("HTTP/1.1 302 Found\r\nlocation: {url}/net.pth\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").into_bytes()
}

fn got(
    url: &str,
    may: &(dyn Fn(usize, &str) -> bool + Send + Sync),
    max: u64,
) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    HttpFetch.get_into(url, may, max, &mut out, &|_| true)?;
    Ok(out)
}

#[test]
fn a_download_goes_only_where_it_may() {
    let (store, stored) = serve(body(NET));
    let (site, _) = serve(sends_to(&store));
    assert_eq!(got(&site, &|_, _| true, 1000).unwrap(), NET);
    assert_eq!(stored.load(Ordering::SeqCst), 1);
    // Sent on to a place it may not take files from: that one is not even asked.
    let (stays, to) = (site.clone(), store.clone());
    let e = got(&site, &move |_, u| u.starts_with(&stays), 1000).unwrap_err();
    assert!(e.to_string().contains("127.0.0.1"), "{e}");
    assert_eq!(stored.load(Ordering::SeqCst), 1, "{to} was asked");
    // The release's own rule: neither is https.
    assert!(got(&site, &release::may, 1000).is_err());
    // Round and round ends.
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let me = format!("http://{}", l.local_addr().unwrap());
    let answer = sends_to(&me);
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let _ = s.read(&mut [0; 2048]);
            let _ = s.write_all(&answer);
        }
    });
    assert!(got(&me, &|_, _| true, 1000).is_err());
}

#[test]
fn no_more_is_read_than_the_entry_says() {
    let (site, _) = serve(body(&[7; 5000]));
    assert_eq!(got(&site, &|_, _| true, 5000).unwrap().len(), 5000);
    assert!(got(&site, &|_, _| true, 4999).is_err());
    // Also of a server that does not say how much is coming.
    let mut endless = b"HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n".to_vec();
    endless.extend(vec![7; 900_000]);
    let (site, _) = serve(endless);
    let mut out = Vec::new();
    assert!(
        HttpFetch
            .get_into(&site, &|_, _| true, 1000, &mut out, &|_| true)
            .is_err()
    );
    assert!(out.len() <= 1000, "{}", out.len());
}

// ---------------------------------------------------------------------------------------------------------------------
// Installing one
// ---------------------------------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn an_entry_takes_its_file_from_the_makers_release() {
    let (s, _site) = listed(&[with_release("cleaner", json!({}))], NET).await;
    let done = takes(&s, "ovs.cleaner").await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(std::fs::read(file(&s)).unwrap(), NET);
    assert!(s.models.installed("ovs.cleaner"));
    // The engine is told which file it is, never where it came from.
    let r = s.models.recipe("ovs.cleaner").unwrap();
    let job = ovs_core::models::generate::engine_job(
        &r,
        &Default::default(),
        std::path::Path::new("C:/out"),
    );
    assert_eq!(job["releaseFiles"], json!({"net.pth": sha(NET)}), "{job}");
    assert_eq!(job["offline"], true);
    checked::before_run(&s.models, &r, None).await.unwrap();
    let c = card(&s, "ovs.cleaner").await.unwrap();
    assert_eq!(
        c["releasePage"], "https://github.com/acme/net/releases/tag/v1.2",
        "{c}"
    );
    // It goes with the model.
    remove(&s, "ovs.cleaner").await;
    assert!(!file(&s).parent().unwrap().exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn another_file_under_that_name_is_not_taken() {
    // As long as it should be; longer; shorter.
    for wrong in [
        &b"THE WEIGHTS OF THE MAKERS"[..],
        b"the weights of the makers and more",
        b"the",
    ] {
        let (s, site) = listed(&[with_release("cleaner", json!({}))], wrong).await;
        let done = takes(&s, "ovs.cleaner").await;
        assert_eq!(done["state"], "failed", "{done}");
        assert!(!s.models.installed("ovs.cleaner"));
        assert!(!s.models.paths.downloads().files.join(sha(NET)).exists());
        // The right one, later, is taken.
        site.put(AT, NET);
        let done = takes(&s, "ovs.cleaner").await;
        assert_eq!(done["state"], "done", "{done}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_entry_with_another_address_is_not_offered() {
    for over in [
        json!({"url": "http://github.com/acme/net/releases/download/v1.2/net.pth"}),
        json!({"url": "https://example.com/acme/net/releases/download/v1.2/net.pth"}),
        json!({"sha256": ""}),
        json!({"sha256": null}),
        json!({"size": null}),
    ] {
        let (s, _site) = start().await;
        _site.publish(
            "20",
            &[
                with_release("cleaner", over.clone()),
                entry("other", json!({})),
            ],
            json!({}),
        );
        refresh(&s).await.unwrap();
        assert!(s.models.recipe("ovs.cleaner").is_none(), "{over}");
        assert!(s.models.recipe("ovs.other").is_some());
    }
}

/// Only the signed list and OVS itself name such files: an agent's model is asked of the person by its Hugging Face
/// repositories, which say whose they are.
#[test]
fn an_agents_model_may_not_name_one() {
    let mut r = agent_models::recipe("musicgen-small");
    r["releases"] = json!([{"url": address(), "size": 1, "sha256": sha(NET)}]);
    let e = agent::check(&agent_models::submitted(r, agent_models::ADAPTER), &[]).unwrap_err();
    assert!(e.contains("recipe.releases"), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_changed_is_not_run_and_is_fetched_again() {
    let (s, _site) = listed(&[with_release("cleaner", json!({}))], NET).await;
    takes(&s, "ovs.cleaner").await;
    let r = s.models.recipe("ovs.cleaner").unwrap();
    std::fs::write(file(&s), b"THE WEIGHTS OF THE MAKERS").unwrap();
    let e = checked::before_run(&s.models, &r, None).await.unwrap_err();
    assert!(e.message().unwrap().contains("net.pth"), "{e:?}");
    assert!(!file(&s).exists() && !s.models.installed("ovs.cleaner"));
    let done = takes(&s, "ovs.cleaner").await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(std::fs::read(file(&s)).unwrap(), NET);
    checked::before_run(&s.models, &r, None).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_on_the_blocked_list_is_not_fetched() {
    let (s, site) = listed(&[with_release("cleaner", json!({}))], NET).await;
    let blocked = s.models.paths.registry_addons().join("blocked.json");
    std::fs::create_dir_all(blocked.parent().unwrap()).unwrap();
    std::fs::write(
        &blocked,
        json!([{"sha256": sha(NET), "why": "It is not theirs."}]).to_string(),
    )
    .unwrap();
    let before = site.asked();
    site.paths();
    let done = takes(&s, "ovs.cleaner").await;
    assert_eq!(done["state"], "failed", "{done}");
    assert!(done.to_string().contains("It is not theirs."), "{done}");
    // Only the entry's own files.
    assert_eq!(site.asked(), before + site.paths().len());
}

// ---------------------------------------------------------------------------------------------------------------------
// Like every other download
// ---------------------------------------------------------------------------------------------------------------------

async fn sizes(s: &Setup) -> Vec<Value> {
    s.core.get("/api/models/storage?again=1").await;
    for _ in 0..1500 {
        let v = s.core.get("/api/models/storage").await.json();
        if v["measuring"] == false {
            return v["sizes"]["rows"].as_array().unwrap().clone();
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("never measured");
}

#[tokio::test(flavor = "multi_thread")]
async fn it_is_counted_and_stays_for_another_model_that_uses_it() {
    let both = [
        with_release("cleaner", json!({})),
        with_release("other", json!({})),
    ];
    let (s, _site) = listed(&both, NET).await;
    takes(&s, "ovs.cleaner").await;
    let row = |rows: &[Value], kind: &str| rows.iter().find(|r| r["kind"] == kind).cloned();
    let one = row(&sizes(&s).await, "model").unwrap();
    assert!(one["bytes"].as_u64().unwrap() >= NET.len() as u64, "{one}");
    takes(&s, "ovs.other").await;
    let shared = row(&sizes(&s).await, "shared").unwrap();
    assert_eq!(
        (&shared["name"], &shared["bytes"]),
        (&json!("net.pth"), &json!(NET.len())),
        "{shared}"
    );
    remove(&s, "ovs.cleaner").await;
    assert!(file(&s).is_file());
    remove(&s, "ovs.other").await;
    assert!(!file(&s).exists());
    // Left by an install that was cut short: named, and the person can remove it.
    crate::model_move::put(&file(&s), NET);
    let left = row(&sizes(&s).await, "leftFiles").unwrap();
    assert_eq!(
        (&left["name"], &left["remove"]),
        (&json!("net.pth"), &json!(true)),
        "{left}"
    );
    ovs_core::models::storage::clear_left(&s.models, left["id"].as_str().unwrap(), false).unwrap();
    assert!(!file(&s).exists());
    for id in ["sha256:..", "sha256:", "sha256:../hf"] {
        assert!(
            ovs_core::models::storage::clear_left(&s.models, id, false).is_err(),
            "{id}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn it_moves_with_the_models_folder() {
    let (s, _site) = listed(&[with_release("cleaner", json!({}))], NET).await;
    takes(&s, "ovs.cleaner").await;
    let (was, t) = (file(&s), Tmp::new("ovs-새 folder-"));
    let to = t.path().join("ovs-models");
    moved(&s.models.paths.home, &to);
    assert_eq!(file(&s), to.join("files").join(sha(NET)).join("net.pth"));
    assert_eq!(std::fs::read(file(&s)).unwrap(), NET);
    assert!(was != file(&s) && s.models.installed("ovs.cleaner"));
    let r = s.models.recipe("ovs.cleaner").unwrap();
    checked::before_run(&s.models, &r, None).await.unwrap();
}

/// What a stopped install read so far is no file of the model.
#[test]
fn a_download_can_be_stopped() {
    let kept = Mutex::new(0);
    let (site, _) = serve(body(&vec![7; 900_000]));
    let mut out = Vec::new();
    let e = HttpFetch
        .get_into(&site, &|_, _| true, 1_000_000, &mut out, &|n| {
            *kept.lock().unwrap() = n;
            false
        })
        .unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::Interrupted);
    assert!(out.len() < 900_000 && *kept.lock().unwrap() > 0);
}
