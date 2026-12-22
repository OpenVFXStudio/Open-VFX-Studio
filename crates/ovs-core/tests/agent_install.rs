//! OVS's own pinned Node for the packages of motion scenes: downloaded from nodejs.org, checked against its SHA-256, and
//! used as it is afterwards.
use crate::common;

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::Tmp;
use ovs_core::agent_install::{Fetch, InstallDeps, NODE_VERSION, NodeDist, ensure_node, node_dist};
use sha2::{Digest, Sha256};

// --- fakes -------------------------------------------------------------------------------------------------------

#[derive(Default)]
struct MapFetch {
    files: HashMap<String, Vec<u8>>,
    asked: Mutex<Vec<String>>,
}

impl Fetch for MapFetch {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        self.asked.lock().unwrap().push(url.to_string());
        self.files
            .get(url)
            .cloned()
            .ok_or_else(|| std::io::Error::other(format!("404 {url}")))
    }
}

// --- helpers -----------------------------------------------------------------------------------------------------

fn sha(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// A Node release archive for this host's format, with `node` and npm's CLI at their release paths.
fn fake_node_archive(dist: &NodeDist) -> Vec<u8> {
    let d = &dist.dir;
    let (node, npm) = if dist.archive.ends_with(".zip") {
        (
            format!("{d}/node.exe"),
            format!("{d}/node_modules/npm/bin/npm-cli.js"),
        )
    } else {
        (
            format!("{d}/bin/node"),
            format!("{d}/lib/node_modules/npm/bin/npm-cli.js"),
        )
    };
    if dist.archive.ends_with(".zip") {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let o = zip::write::SimpleFileOptions::default();
        for (name, body) in [(&node, "fake node"), (&npm, "// npm")] {
            w.start_file(name.as_str(), o).unwrap();
            w.write_all(body.as_bytes()).unwrap();
        }
        w.finish().unwrap().into_inner()
    } else {
        let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut t = tar::Builder::new(gz);
        for (name, body) in [(&node, "fake node"), (&npm, "// npm")] {
            let mut h = tar::Header::new_gnu();
            h.set_size(body.len() as u64);
            h.set_mode(0o755);
            h.set_cksum();
            t.append_data(&mut h, name, body.as_bytes()).unwrap();
        }
        t.into_inner().unwrap().finish().unwrap()
    }
}

fn host_dist() -> NodeDist {
    node_dist(std::env::consts::OS, std::env::consts::ARCH).expect("a supported test host")
}

fn url(dist: &NodeDist) -> String {
    format!("https://nodejs.org/dist/v{NODE_VERSION}/{}", dist.archive)
}

fn node_exe(root: &Path, dist: &NodeDist) -> PathBuf {
    let d = root.join(&dist.dir);
    if dist.archive.ends_with(".zip") {
        d.join("node.exe")
    } else {
        d.join("bin").join("node")
    }
}

fn npm_cli(root: &Path, dist: &NodeDist) -> PathBuf {
    let d = root.join(&dist.dir);
    if dist.archive.ends_with(".zip") {
        d.join("node_modules")
            .join("npm")
            .join("bin")
            .join("npm-cli.js")
    } else {
        d.join("lib")
            .join("node_modules")
            .join("npm")
            .join("bin")
            .join("npm-cli.js")
    }
}

struct Env {
    _tmp: Tmp,
    home: PathBuf,
}

/// An OVS home whose path has a space and Korean; the agents folder inside it.
fn env() -> Env {
    let tmp = Tmp::new("ovs-install-");
    let home = tmp.path().join("ovs home 홈");
    std::fs::create_dir_all(&home).unwrap();
    Env { _tmp: tmp, home }
}

fn deps(fetch: Arc<MapFetch>, dist: NodeDist) -> InstallDeps {
    InstallDeps {
        spawner: ovs_core::real_spawner(),
        fetch,
        node_dist: Some(dist),
        ffmpeg_dist: None,
    }
}

// --- tests -------------------------------------------------------------------------------------------------------

#[test]
fn node_dist_names_the_official_archives() {
    let v = NODE_VERSION;
    let win = node_dist("windows", "x86_64").unwrap();
    assert_eq!(win.archive, format!("node-v{v}-win-x64.zip"));
    assert_eq!(win.dir, format!("node-v{v}-win-x64"));
    assert_eq!(
        node_dist("macos", "aarch64").unwrap().archive,
        format!("node-v{v}-darwin-arm64.tar.gz")
    );
    assert_eq!(
        node_dist("linux", "x86_64").unwrap().archive,
        format!("node-v{v}-linux-x64.tar.gz")
    );
    assert!(node_dist("freebsd", "x86_64").is_none());
    for (os, arch) in [
        ("windows", "x86_64"),
        ("windows", "aarch64"),
        ("macos", "aarch64"),
        ("macos", "x86_64"),
        ("linux", "x86_64"),
        ("linux", "aarch64"),
    ] {
        let d = node_dist(os, arch).unwrap();
        assert_eq!(d.sha256.len(), 64, "{os} {arch}: a pinned SHA-256");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_already_there_is_used_as_it_is() {
    let e = env();
    let dist = host_dist();
    let node = node_exe(&e.home.join("runtime"), &dist);
    std::fs::create_dir_all(node.parent().unwrap()).unwrap();
    std::fs::write(&node, "node").unwrap();
    let fetch = Arc::new(MapFetch::default());
    let got = ensure_node(&e.home, &deps(fetch.clone(), dist), &|_| {})
        .await
        .unwrap();
    assert_eq!(got, node);
    assert!(fetch.asked.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn first_use_downloads_a_checked_node() {
    let e = env();
    let base = host_dist();
    let archive = fake_node_archive(&base);
    let dist = NodeDist {
        sha256: sha(&archive),
        ..base
    };
    let fetch = Arc::new(MapFetch {
        files: HashMap::from([(url(&dist), archive)]),
        ..Default::default()
    });
    let lines = Mutex::new(Vec::<String>::new());
    let got = ensure_node(&e.home, &deps(fetch.clone(), dist.clone()), &|l| {
        lines.lock().unwrap().push(l)
    })
    .await
    .unwrap();
    let root = e.home.join("runtime");
    assert_eq!(got, node_exe(&root, &dist));
    assert!(npm_cli(&root, &dist).is_file());
    assert_eq!(*fetch.asked.lock().unwrap(), vec![url(&dist)]);
    let log = lines.lock().unwrap().join("\n");
    assert!(log.contains("Node.js"), "{log}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_checksum_is_refused_and_nothing_is_extracted() {
    let e = env();
    let dist = host_dist(); // the pinned hash, which the fake archive does not match
    let fetch = Arc::new(MapFetch {
        files: HashMap::from([(url(&dist), fake_node_archive(&dist))]),
        ..Default::default()
    });
    let err = ensure_node(&e.home, &deps(fetch, dist.clone()), &|_| {})
        .await
        .unwrap_err();
    assert_eq!(err.status.as_u16(), 502);
    assert_eq!(err.code, "DownloadFailed");
    assert!(!e.home.join("runtime").join(&dist.dir).exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_download_is_download_failed() {
    let e = env();
    let err = ensure_node(
        &e.home,
        &deps(Arc::new(MapFetch::default()), host_dist()),
        &|_| {},
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "DownloadFailed");
    assert!(err.message.contains("nodejs.org"), "{}", err.message);
}
