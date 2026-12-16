//! First use of an in-app agent: the core gets its own pinned Node (downloaded from nodejs.org, SHA-256 checked) and
//! installs the agent's ACP adapter into `<OVS home>/agents` with that Node's npm. Nothing is shipped with the app.
use crate::common;

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::Tmp;
use ovs_core::acp_launch::{AcpRuntime, CLAUDE_ADAPTER, CODEX_ADAPTER, adapter_entry};
use ovs_core::agent_install::{
    ADAPTER_VERSIONS, Fetch, InstallDeps, NODE_VERSION, NodeDist, ensure_agent, node_dist,
};
use ovs_core::process::{BoxFuture, ChildProc, SpawnSpec, Spawned, Spawner};
use ovs_core::settings::AgentChoice;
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

struct Exit(Option<i32>);
impl ChildProc for Exit {
    fn wait(&mut self) -> BoxFuture<'_, std::io::Result<Option<i32>>> {
        let code = self.0;
        Box::pin(async move { Ok(code) })
    }
    fn start_kill(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// `(stdout, stderr, exit code)` for a spawn.
type Reply = Box<dyn Fn(&SpawnSpec) -> (String, String, i32) + Send + Sync>;

/// Answers each spawn with `reply(spec)` and records the specs.
struct Scripted {
    reply: Reply,
    specs: Mutex<Vec<SpawnSpec>>,
}

impl Scripted {
    fn new(
        reply: impl Fn(&SpawnSpec) -> (String, String, i32) + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Scripted {
            reply: Box::new(reply),
            specs: Mutex::new(Vec::new()),
        })
    }
    fn specs(&self) -> Vec<SpawnSpec> {
        self.specs.lock().unwrap().clone()
    }
}

impl Spawner for Scripted {
    fn spawn(&self, spec: &SpawnSpec) -> std::io::Result<Spawned> {
        self.specs.lock().unwrap().push(spec.clone());
        let (out, err, code) = (self.reply)(spec);
        Ok(Spawned {
            stdin: None,
            stdout: Some(Box::new(std::io::Cursor::new(out.into_bytes()))),
            stderr: Some(Box::new(std::io::Cursor::new(err.into_bytes()))),
            child: Box::new(Exit(Some(code))),
        })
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
    rt: AcpRuntime,
}

/// An OVS home whose path has a space and Korean; the agents folder inside it.
fn env() -> Env {
    let tmp = Tmp::new("ovs-install-");
    let home = tmp.path().join("ovs home 홈");
    std::fs::create_dir_all(&home).unwrap();
    let rt = AcpRuntime::resolve(&home, None, None);
    Env {
        _tmp: tmp,
        home,
        rt,
    }
}

fn install_adapter(agents: &Path, pkg: &str) {
    let f = adapter_entry(agents, pkg);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(f, "// adapter").unwrap();
}

fn deps(spawner: Arc<Scripted>, fetch: Arc<MapFetch>, dist: NodeDist) -> InstallDeps {
    InstallDeps {
        spawner,
        fetch,
        node_dist: Some(dist),
        ffmpeg_dist: None,
    }
}

fn version_of(pkg: &str) -> &'static str {
    ADAPTER_VERSIONS
        .iter()
        .find(|(p, _)| *p == pkg)
        .map(|(_, v)| *v)
        .unwrap()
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

#[test]
fn the_adapter_versions_are_pinned() {
    assert_eq!(version_of(CLAUDE_ADAPTER), "0.115.0");
    assert_eq!(version_of(CODEX_ADAPTER), "2.13.0");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_installed_agent_needs_nothing() {
    let e = env();
    let dist = host_dist();
    let root = e.home.join("runtime");
    let node = node_exe(&root, &dist);
    std::fs::create_dir_all(node.parent().unwrap()).unwrap();
    std::fs::write(&node, "node").unwrap();
    install_adapter(&e.rt.agents_dir, CLAUDE_ADAPTER);
    let sp = Scripted::new(|_| (String::new(), String::new(), 0));
    let fetch = Arc::new(MapFetch::default());
    let got = ensure_agent(
        AgentChoice::Claude,
        &e.rt,
        &e.home,
        &deps(sp.clone(), fetch.clone(), dist),
        &|_| {},
    )
    .await
    .unwrap();
    assert_eq!(got.node, Some(node));
    assert!(sp.specs().is_empty());
    assert!(fetch.asked.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn first_use_downloads_a_checked_node_then_npm_installs_the_adapter() {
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
    let agents = e.rt.agents_dir.clone();
    let sp = Scripted::new(move |_| {
        install_adapter(&agents, CODEX_ADAPTER); // what npm install leaves behind
        (String::new(), String::new(), 0)
    });
    let lines = Mutex::new(Vec::<String>::new());
    let got = ensure_agent(
        AgentChoice::Codex,
        &e.rt,
        &e.home,
        &deps(sp.clone(), fetch.clone(), dist.clone()),
        &|l| lines.lock().unwrap().push(l),
    )
    .await
    .unwrap();

    let root = e.home.join("runtime");
    let node = node_exe(&root, &dist);
    assert_eq!(got.node.as_deref(), Some(node.as_path()));
    assert_eq!(got.agents_dir, e.rt.agents_dir);
    assert!(npm_cli(&root, &dist).is_file());
    assert_eq!(*fetch.asked.lock().unwrap(), vec![url(&dist)]);

    let specs = sp.specs();
    assert_eq!(specs.len(), 1);
    assert_eq!(specs[0].program, node.into_os_string());
    let args: Vec<String> = specs[0]
        .args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        args,
        vec![
            npm_cli(&root, &dist).to_string_lossy().into_owned(),
            "install".into(),
            "--prefix".into(),
            e.rt.agents_dir.to_string_lossy().into_owned(),
            "--no-audit".into(),
            "--no-fund".into(),
            "--omit=dev".into(),
            format!("{CODEX_ADAPTER}@2.13.0"),
        ]
    );
    let log = lines.lock().unwrap().join("\n");
    assert!(log.contains("Node.js"), "{log}");
    assert!(log.contains("Codex"), "{log}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_checksum_is_refused_and_nothing_is_extracted() {
    let e = env();
    let dist = host_dist(); // the pinned hash, which the fake archive does not match
    let fetch = Arc::new(MapFetch {
        files: HashMap::from([(url(&dist), fake_node_archive(&dist))]),
        ..Default::default()
    });
    let sp = Scripted::new(|_| (String::new(), String::new(), 0));
    let err = ensure_agent(
        AgentChoice::Claude,
        &e.rt,
        &e.home,
        &deps(sp.clone(), fetch, dist.clone()),
        &|_| {},
    )
    .await
    .unwrap_err();
    assert_eq!(err.status.as_u16(), 502);
    assert_eq!(err.code, "DownloadFailed");
    assert!(!e.home.join("runtime").join(&dist.dir).exists());
    assert!(sp.specs().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_download_is_download_failed() {
    let e = env();
    let sp = Scripted::new(|_| (String::new(), String::new(), 0));
    let err = ensure_agent(
        AgentChoice::Claude,
        &e.rt,
        &e.home,
        &deps(sp, Arc::new(MapFetch::default()), host_dist()),
        &|_| {},
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "DownloadFailed");
    assert!(err.message.contains("nodejs.org"), "{}", err.message);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_npm_install_reports_its_last_stderr_line() {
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
    let sp = Scripted::new(|_| {
        (
            String::new(),
            "npm warn something\nnpm error network timeout\n\n".into(),
            1,
        )
    });
    let err = ensure_agent(
        AgentChoice::Claude,
        &e.rt,
        &e.home,
        &deps(sp, fetch, dist),
        &|_| {},
    )
    .await
    .unwrap_err();
    assert_eq!(err.status.as_u16(), 502);
    assert_eq!(err.code, "InstallFailed");
    assert!(
        err.message.contains("npm error network timeout"),
        "{}",
        err.message
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_from_ovs_node_is_used_as_is() {
    let e = env();
    let dist = host_dist();
    let own = e.home.join("my node");
    let node = node_exe(&own, &dist);
    std::fs::create_dir_all(node.parent().unwrap()).unwrap();
    std::fs::write(&node, "node").unwrap();
    let rt = AcpRuntime {
        node: Some(node.clone()),
        ..e.rt.clone()
    };
    install_adapter(&rt.agents_dir, CLAUDE_ADAPTER);
    let fetch = Arc::new(MapFetch::default());
    let sp = Scripted::new(|_| (String::new(), String::new(), 0));
    let got = ensure_agent(
        AgentChoice::Claude,
        &rt,
        &e.home,
        &deps(sp, fetch.clone(), dist),
        &|_| {},
    )
    .await
    .unwrap();
    assert_eq!(got.node, Some(node));
    assert!(fetch.asked.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn custom_and_external_agents_install_nothing() {
    let e = env();
    let fetch = Arc::new(MapFetch::default());
    let sp = Scripted::new(|_| (String::new(), String::new(), 0));
    for agent in [AgentChoice::Custom, AgentChoice::External] {
        let got = ensure_agent(
            agent,
            &e.rt,
            &e.home,
            &deps(sp.clone(), fetch.clone(), host_dist()),
            &|_| {},
        )
        .await
        .unwrap();
        assert_eq!(got, e.rt);
    }
    assert!(sp.specs().is_empty());
    assert!(fetch.asked.lock().unwrap().is_empty());
}
