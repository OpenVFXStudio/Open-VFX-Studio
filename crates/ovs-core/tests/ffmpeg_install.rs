//! OVS's own ffmpeg: a pinned LGPL build (FFmpeg-Builds), SHA-256 checked, unpacked into `<OVS home>/runtime/ffmpeg`,
//! where the media code finds it before anything on PATH. Nothing is installed on the system.
use crate::common;

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::{FakeSpawner, Tmp};
use ovs_core::agent_install::{Fetch, InstallDeps};
use ovs_core::ffmpeg_install::{
    FFMPEG_BUILD, FFMPEG_RELEASE_URL, FfmpegDist, ensure_ffmpeg, ffmpeg_dist,
};
use ovs_media::managed_tool;
use sha2::{Digest, Sha256};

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

    /// Like a network read: the bytes arrive in four pieces.
    fn get_progress(
        &self,
        url: &str,
        progress: &(dyn Fn(u64, Option<u64>) + Send + Sync),
    ) -> std::io::Result<Vec<u8>> {
        let bytes = self.get(url)?;
        let total = bytes.len() as u64;
        for k in 1..=4 {
            progress(total * k / 4, Some(total));
        }
        Ok(bytes)
    }
}

fn sha(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// A release archive in `dist`'s format (zip or tar.xz) with `bin/ffmpeg` and `bin/ffprobe` under its folder.
fn archive(dist: &FfmpegDist) -> Vec<u8> {
    let ext = if dist.archive.ends_with(".zip") {
        ".exe"
    } else {
        ""
    };
    let files: Vec<(String, &str)> = ["ffmpeg", "ffprobe"]
        .iter()
        .map(|t| (format!("{}/bin/{t}{ext}", dist.dir), "binary"))
        .chain([(format!("{}/LICENSE.txt", dist.dir), "LGPL")])
        .collect();
    if dist.archive.ends_with(".zip") {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, body) in &files {
            w.start_file(name.as_str(), zip::write::SimpleFileOptions::default())
                .unwrap();
            w.write_all(body.as_bytes()).unwrap();
        }
        w.finish().unwrap().into_inner()
    } else {
        let mut t = tar::Builder::new(Vec::new());
        for (name, body) in &files {
            let mut h = tar::Header::new_gnu();
            h.set_size(body.len() as u64);
            h.set_mode(0o755);
            h.set_cksum();
            t.append_data(&mut h, name, body.as_bytes()).unwrap();
        }
        let tar_bytes = t.into_inner().unwrap();
        let mut xz =
            lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1)).unwrap();
        xz.write_all(&tar_bytes).unwrap();
        xz.finish().unwrap()
    }
}

fn host() -> FfmpegDist {
    ffmpeg_dist(std::env::consts::OS, std::env::consts::ARCH).expect("a supported test host")
}

fn url(d: &FfmpegDist) -> String {
    format!("{FFMPEG_RELEASE_URL}/{}", d.archive)
}

/// `dist` with the archive's real checksum, and a fetch that serves it.
fn served(base: FfmpegDist) -> (FfmpegDist, Arc<MapFetch>) {
    let bytes = archive(&base);
    let d = FfmpegDist {
        sha256: sha(&bytes),
        ..base
    };
    let f = Arc::new(MapFetch {
        files: HashMap::from([(url(&d), bytes)]),
        ..Default::default()
    });
    (d, f)
}

fn deps(fetch: Arc<MapFetch>, dist: FfmpegDist) -> InstallDeps {
    InstallDeps {
        spawner: FakeSpawner::new(),
        fetch,
        node_dist: None,
        ffmpeg_dist: Some(dist),
    }
}

fn home(tmp: &Tmp) -> PathBuf {
    let h = tmp.path().join("ovs home 홈");
    std::fs::create_dir_all(&h).unwrap();
    h
}

#[test]
fn the_pinned_builds_are_lgpl_for_windows_and_linux() {
    let v = FFMPEG_BUILD;
    let win = ffmpeg_dist("windows", "x86_64").unwrap();
    assert_eq!(win.archive, format!("ffmpeg-{v}-win64-lgpl-8.1.zip"));
    assert_eq!(win.dir, format!("ffmpeg-{v}-win64-lgpl-8.1"));
    assert_eq!(
        ffmpeg_dist("linux", "x86_64").unwrap().archive,
        format!("ffmpeg-{v}-linux64-lgpl-8.1.tar.xz")
    );
    for (os, arch) in [
        ("windows", "x86_64"),
        ("windows", "aarch64"),
        ("linux", "x86_64"),
        ("linux", "aarch64"),
    ] {
        let d = ffmpeg_dist(os, arch).unwrap();
        assert!(d.archive.contains("-lgpl-"), "{}", d.archive);
        assert_eq!(d.sha256.len(), 64);
    }
    assert!(
        ffmpeg_dist("macos", "aarch64").is_none(),
        "no Mac builds: a system ffmpeg is used there"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn first_use_downloads_checks_and_unpacks_into_the_ovs_folder() {
    let tmp = Tmp::new("ovs-ffmpeg-");
    let h = home(&tmp);
    let (d, fetch) = served(host());
    let lines = Mutex::new(Vec::<String>::new());
    let bin = ensure_ffmpeg(&h, &deps(fetch.clone(), d.clone()), &|l| {
        lines.lock().unwrap().push(l)
    })
    .await
    .unwrap();
    assert_eq!(bin, h.join("runtime").join("ffmpeg").join("bin"));
    assert!(managed_tool(&h, "ffmpeg").is_file());
    assert!(managed_tool(&h, "ffprobe").is_file());
    assert_eq!(
        std::fs::read_to_string(h.join("runtime").join("ffmpeg").join("build.txt")).unwrap(),
        FFMPEG_BUILD
    );
    assert_eq!(*fetch.asked.lock().unwrap(), vec![url(&d)]);
    assert!(
        lines
            .lock()
            .unwrap()
            .join("\n")
            .contains("Downloading ffmpeg")
    );
    // No leftovers from unpacking.
    let left: Vec<_> = std::fs::read_dir(h.join("runtime"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, vec!["ffmpeg".to_string()]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_installed_build_is_kept_and_another_build_is_replaced() {
    let tmp = Tmp::new("ovs-ffmpeg-");
    let h = home(&tmp);
    let (d, fetch) = served(host());
    ensure_ffmpeg(&h, &deps(fetch.clone(), d.clone()), &|_| {})
        .await
        .unwrap();
    ensure_ffmpeg(&h, &deps(fetch.clone(), d.clone()), &|_| {})
        .await
        .unwrap();
    assert_eq!(
        fetch.asked.lock().unwrap().len(),
        1,
        "same build: nothing fetched"
    );

    std::fs::write(
        h.join("runtime").join("ffmpeg").join("build.txt"),
        "n7.0-old",
    )
    .unwrap();
    ensure_ffmpeg(&h, &deps(fetch.clone(), d), &|_| {})
        .await
        .unwrap();
    assert_eq!(
        fetch.asked.lock().unwrap().len(),
        2,
        "another build: replaced"
    );
    assert_eq!(
        std::fs::read_to_string(h.join("runtime").join("ffmpeg").join("build.txt")).unwrap(),
        FFMPEG_BUILD
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_checksum_is_refused_and_nothing_is_installed() {
    let tmp = Tmp::new("ovs-ffmpeg-");
    let h = home(&tmp);
    let base = host(); // the pinned checksum, which the test archive does not match
    let fetch = Arc::new(MapFetch {
        files: HashMap::from([(url(&base), archive(&base))]),
        ..Default::default()
    });
    let e = ensure_ffmpeg(&h, &deps(fetch, base), &|_| {})
        .await
        .unwrap_err();
    assert_eq!(e.code, "DownloadFailed");
    assert!(!h.join("runtime").join("ffmpeg").exists());
}

/// Both formats unpack on any host: the Linux tar.xz is checked here too.
#[tokio::test(flavor = "multi_thread")]
async fn a_tar_xz_release_unpacks() {
    let tmp = Tmp::new("ovs-ffmpeg-");
    let h = home(&tmp);
    let linux = ffmpeg_dist("linux", "x86_64").unwrap();
    let (d, fetch) = served(linux);
    let bin = ensure_ffmpeg(&h, &deps(fetch, d), &|_| {}).await.unwrap();
    // The linux archive holds `bin/ffmpeg` without .exe.
    assert!(bin.join("ffmpeg").is_file());
    assert!(Path::new(&bin.join("ffprobe")).is_file());
}

/// At startup without ffmpeg, the core installs it as a job the studio shows in Jobs.
#[tokio::test(flavor = "multi_thread")]
async fn the_install_runs_as_a_job_the_studio_shows() {
    let core = common::Core::boot().await;
    let tmp = Tmp::new("ovs-ffmpeg-");
    let h = home(&tmp);
    let (d, fetch) = served(host());
    let svc = core.handle().service().clone();
    let id = ovs_core::ffmpeg_install::start_install_job(&svc, h.clone(), deps(fetch, d));
    common::until("the install job", || {
        svc.jobs().get(&id).is_some_and(|j| !j.state.is_live())
    })
    .await;
    let j = svc.jobs().get(&id).unwrap();
    assert_eq!(j.state, ovs_core::JobState::Done, "{:?}", j.error);
    assert_eq!(j.label, "Download ffmpeg");
    // The studio says it in the user's language from its kind and subject.
    assert_eq!(
        (j.kind.as_str(), j.subject.as_deref()),
        ("install", Some("ffmpeg"))
    );
    assert!(
        j.log.iter().any(|l| l.starts_with("Downloading ffmpeg")),
        "{:?}",
        j.log
    );
    assert!(managed_tool(&h, "ffmpeg").is_file());
}

/// Progress reaches the job: the Jobs tab shows the download filling up, not 0% until done.
#[tokio::test(flavor = "multi_thread")]
async fn the_download_reports_its_progress() {
    let tmp = Tmp::new("ovs-ffmpeg-");
    let h = home(&tmp);
    let (d, fetch) = served(host());
    let seen = Arc::new(Mutex::new(Vec::<f64>::new()));
    let s2 = seen.clone();
    let progress: ovs_core::agent_install::Progress = Arc::new(move |f| s2.lock().unwrap().push(f));
    ovs_core::ffmpeg_install::ensure_ffmpeg_with_progress(&h, &deps(fetch, d), &|_| {}, progress)
        .await
        .unwrap();
    let seen = seen.lock().unwrap().clone();
    assert!(seen.len() >= 2, "{seen:?}");
    assert!(
        seen.windows(2).all(|w| w[0] <= w[1]),
        "never goes back: {seen:?}"
    );
    assert!(
        seen.iter().any(|f| *f > 0.0 && *f < 1.0),
        "partway values: {seen:?}"
    );
    assert_eq!(seen.last().copied(), Some(1.0));
}

/// The real downloader reads in pieces and reports bytes against Content-Length.
#[tokio::test(flavor = "multi_thread")]
async fn http_fetch_reports_bytes_as_they_arrive() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let body = vec![7u8; 300_000];
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let b2 = body.clone();
    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut req = [0u8; 2048];
        let _ = sock.read(&mut req).await;
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n",
            b2.len()
        );
        sock.write_all(head.as_bytes()).await.unwrap();
        for chunk in b2.chunks(50_000) {
            sock.write_all(chunk).await.unwrap();
            sock.flush().await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    });
    let calls = Arc::new(Mutex::new(Vec::<(u64, Option<u64>)>::new()));
    let c2 = calls.clone();
    let url = format!("http://127.0.0.1:{port}/ffmpeg.zip");
    let got = tokio::task::spawn_blocking(move || {
        ovs_core::agent_install::HttpFetch
            .get_progress(&url, &move |n, total| c2.lock().unwrap().push((n, total)))
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(got, body);
    let calls = calls.lock().unwrap().clone();
    assert!(calls.len() >= 2, "{calls:?}");
    assert_eq!(calls.last().copied(), Some((300_000, Some(300_000))));
}
