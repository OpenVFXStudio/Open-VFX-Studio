//! Checked downloads into the OVS home, and OVS's own pinned Node.js (the official release archive from nodejs.org,
//! checked against a SHA-256 pinned here) in `<OVS home>/runtime`, for the packages of motion scenes. The agents need
//! none of it: they are the person's own programs ([`crate::agent_link`]).
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use sha2::{Digest, Sha256};

use crate::errors::{ApiError, ApiResult};
use crate::process::Spawner;
use crate::settings::AgentChoice;

/// The Node.js release (LTS).
pub const NODE_VERSION: &str = "26.14.0";

/// SHA-256 of the `node-v{NODE_VERSION}-*` archives (from nodejs.org's SHASUMS256.txt).
const NODE_SHA256: [(&str, &str); 6] = [
    (
        "win-x64.zip",
        "3a86e25cddbf8d669289f91130c59ba6b0d4a0f4726a5a1d85f26ea50806920c",
    ),
    (
        "win-arm64.zip",
        "0ac064b041fe012ca8f95ee97f021f1d9538bb01b891d069a26a1874d1a17c20",
    ),
    (
        "darwin-arm64.tar.gz",
        "1c65aaa7d4f1a86e3448f09c536ea45f6e23e2ef472390eee080e9a8deb9a1fe",
    ),
    (
        "darwin-x64.tar.gz",
        "beb83702da2b17cef03a9b714ece776ccdc4cc424c21d6403e4f5d12d9a74ce8",
    ),
    (
        "linux-x64.tar.gz",
        "a7fa9204c3f21869de0e3e6658ad8fbd119ade99de373d5791c3b72a7f34341c",
    ),
    (
        "linux-arm64.tar.gz",
        "206121672327663b8b41d73a3a72bd412f4e5d336aad55cbdb3abe4af06787c7",
    ),
];

/// One Node.js release archive: its file name, the folder it unpacks to, and its SHA-256 (hex).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeDist {
    pub archive: String,
    pub dir: String,
    pub sha256: String,
}

/// The archive for `os`/`arch` as `std::env::consts` names them; `None` where Node ships none we support.
pub fn node_dist(os: &str, arch: &str) -> Option<NodeDist> {
    let plat = match (os, arch) {
        ("windows", "x86_64") => "win-x64",
        ("windows", "aarch64") => "win-arm64",
        ("macos", "aarch64") => "darwin-arm64",
        ("macos", "x86_64") => "darwin-x64",
        ("linux", "x86_64") => "linux-x64",
        ("linux", "aarch64") => "linux-arm64",
        _ => return None,
    };
    let ext = if os == "windows" { "zip" } else { "tar.gz" };
    let key = format!("{plat}.{ext}");
    let sha = NODE_SHA256.iter().find(|(k, _)| *k == key)?.1;
    Some(NodeDist {
        archive: format!("node-v{NODE_VERSION}-{key}"),
        dir: format!("node-v{NODE_VERSION}-{plat}"),
        sha256: sha.to_string(),
    })
}

/// Downloads a file. Blocking.
pub trait Fetch: Send + Sync {
    fn get(&self, url: &str) -> io::Result<Vec<u8>>;

    /// [`get`](Self::get) with `Authorization: Bearer <token>`. A refusal (401/403) is an error whose message starts
    /// with the status code, so callers can tell a refusal from an unreachable host. Redirects are followed (a gated
    /// file's `resolve` URL goes on to the CDN); the HTTP client (reqwest) drops the `Authorization` header when a
    /// redirect leaves the host, so the token reaches `url`'s host only. Default: unsupported.
    fn get_bearer(&self, _url: &str, _token: &str) -> io::Result<Vec<u8>> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "authenticated downloads are not supported here",
        ))
    }

    /// A HEAD request with `Authorization: Bearer <token>`: the status code, whatever it is (a redirect is not
    /// followed: a 302 from a file's `resolve` URL means the account may read it). The token goes to that URL only.
    /// Default: unsupported.
    fn head_bearer(&self, _url: &str, _token: &str) -> io::Result<u16> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "authenticated probes are not supported here",
        ))
    }

    /// Bytes `start..=end` of `url` (an HTTP Range request), with `Authorization: Bearer <token>` when a token is
    /// given (redirects are followed as in [`get_bearer`](Self::get_bearer): the token reaches `url`'s host only). At
    /// most `end - start + 1` bytes are read, even from a server that ignores the range. A refusal is an error whose
    /// message starts with the status code. Default: unsupported.
    fn get_range(
        &self,
        _url: &str,
        _token: Option<&str>,
        _start: u64,
        _end: u64,
    ) -> io::Result<Vec<u8>> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "range requests are not supported here",
        ))
    }

    /// POSTs `form` as `application/x-www-form-urlencoded` and returns the answer's body (an OAuth token endpoint). A
    /// non-2xx answer is an error whose message starts with the status code, then the OAuth `error` code if the answer
    /// has one (`400 Bad Request: invalid_grant`); never the form or the rest of the body. Default: unsupported.
    fn post_form(&self, _url: &str, _form: &[(&str, &str)]) -> io::Result<Vec<u8>> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "form posts are not supported here",
        ))
    }

    /// [`get`](Self::get) for a body that must not pass `max` bytes: an error when it does. Default: reads it all, then
    /// checks.
    fn get_capped(&self, url: &str, max: u64) -> io::Result<Vec<u8>> {
        let b = self.get(url)?;
        if b.len() as u64 > max {
            return Err(io::Error::other("the answer is too big"));
        }
        Ok(b)
    }

    /// Writes `url` to `out`, at most `max` bytes. Each address asked, the first (0) and those it is sent on to, must
    /// pass `may`: one that does not is an error, and is not asked. Nothing but the address goes along. `go_on` is told
    /// the bytes so far; `false` ends it (`Interrupted`). Default: reads it all, then checks.
    fn get_into(
        &self,
        url: &str,
        may: &(dyn Fn(usize, &str) -> bool + Send + Sync),
        max: u64,
        out: &mut dyn io::Write,
        go_on: &(dyn Fn(u64) -> bool + Send + Sync),
    ) -> io::Result<()> {
        if !may(0, url) {
            return Err(not_from(url));
        }
        let b = self.get_capped(url, max)?;
        out.write_all(&b)?;
        if !go_on(b.len() as u64) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        Ok(())
    }

    /// [`get`](Self::get), calling `progress(bytes so far, total if known)` as it goes. Default: once, at the end.
    fn get_progress(
        &self,
        url: &str,
        progress: &(dyn Fn(u64, Option<u64>) + Send + Sync),
    ) -> io::Result<Vec<u8>> {
        let bytes = self.get(url)?;
        let n = bytes.len() as u64;
        progress(n, Some(n));
        Ok(bytes)
    }
}

fn not_from(url: &str) -> io::Error {
    let host = url.split('/').nth(2).unwrap_or(url);
    io::Error::other(format!("OVS takes no files from there ({host})"))
}

/// Reports a job's progress, 0..=1.
pub type Progress = Arc<dyn Fn(f64) + Send + Sync>;

/// How long [`HttpFetch::get_bearer`] waits: a gated repository's metadata (or `whoami`) is read like an anonymous
/// one, within [`crate::models::hub::HUB_TIMEOUT`].
pub const BEARER_READ_TIMEOUT: Duration = crate::models::hub::HUB_TIMEOUT;

/// HTTPS with the system's TLS.
pub struct HttpFetch;

impl Fetch for HttpFetch {
    fn get(&self, url: &str) -> io::Result<Vec<u8>> {
        self.get_progress(url, &|_, _| {})
    }

    fn get_bearer(&self, url: &str, token: &str) -> io::Result<Vec<u8>> {
        let client = reqwest::blocking::Client::builder()
            .timeout(BEARER_READ_TIMEOUT)
            .user_agent("open-vfx-studio")
            .build()
            .map_err(io::Error::other)?;
        let mut res = client
            .get(url)
            .bearer_auth(token)
            .send()
            .map_err(io::Error::other)?;
        let status = res.status();
        if !status.is_success() {
            // "401 Unauthorized": the code first, so a refusal can be told from a network failure.
            return Err(io::Error::other(status.to_string()));
        }
        let mut out = Vec::new();
        res.read_to_end(&mut out)?;
        Ok(out)
    }

    fn head_bearer(&self, url: &str, token: &str) -> io::Result<u16> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(5))
            // The answer is the point; and the token must not follow a redirect to the CDN.
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("open-vfx-studio")
            .build()
            .map_err(io::Error::other)?;
        let res = client
            .head(url)
            .bearer_auth(token)
            .send()
            .map_err(io::Error::other)?;
        Ok(res.status().as_u16())
    }

    fn get_range(
        &self,
        url: &str,
        token: Option<&str>,
        start: u64,
        end: u64,
    ) -> io::Result<Vec<u8>> {
        if end < start {
            return Ok(Vec::new());
        }
        let client = reqwest::blocking::Client::builder()
            .timeout(BEARER_READ_TIMEOUT)
            .user_agent("open-vfx-studio")
            .build()
            .map_err(io::Error::other)?;
        let mut req = client
            .get(url)
            .header("range", format!("bytes={start}-{end}"));
        if let Some(t) = token {
            req = req.bearer_auth(t);
        }
        let res = req.send().map_err(io::Error::other)?;
        let status = res.status();
        if !status.is_success() {
            return Err(io::Error::other(status.to_string()));
        }
        // A server that ignores the range answers the whole file (200): read only what was asked for, from its start.
        let want = end - start + 1;
        let skip = if status.as_u16() == 206 { 0 } else { start };
        let mut out = Vec::new();
        res.take(skip + want).read_to_end(&mut out)?;
        Ok(out.split_off((skip as usize).min(out.len())))
    }

    /// At most `max + 1` bytes are read, 20 s in all.
    fn get_capped(&self, url: &str, max: u64) -> io::Result<Vec<u8>> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent("open-vfx-studio")
            .build()
            .map_err(io::Error::other)?;
        let res = client.get(url).send().map_err(io::Error::other)?;
        if !res.status().is_success() {
            return Err(io::Error::other(res.status().to_string()));
        }
        let mut out = Vec::new();
        res.take(max + 1).read_to_end(&mut out)?;
        if out.len() as u64 > max {
            return Err(io::Error::other("the answer is too big"));
        }
        Ok(out)
    }

    /// 60 s without an answer or a byte ends it.
    fn get_into(
        &self,
        url: &str,
        may: &(dyn Fn(usize, &str) -> bool + Send + Sync),
        max: u64,
        out: &mut dyn io::Write,
        go_on: &(dyn Fn(u64) -> bool + Send + Sync),
    ) -> io::Result<()> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(60))
            // Followed here, each address looked at first.
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("open-vfx-studio")
            .build()
            .map_err(io::Error::other)?;
        let mut at = reqwest::Url::parse(url).map_err(io::Error::other)?;
        for hop in 0..4 {
            if !may(hop, at.as_str()) {
                return Err(not_from(at.as_str()));
            }
            let mut res = client.get(at.clone()).send().map_err(io::Error::other)?;
            let status = res.status();
            if status.is_redirection() {
                let to = res.headers().get("location").and_then(|v| v.to_str().ok());
                let to = to.ok_or_else(|| io::Error::other(status.to_string()))?;
                at = at.join(to).map_err(io::Error::other)?;
                continue;
            }
            if !status.is_success() {
                return Err(io::Error::other(status.to_string()));
            }
            let too_big = || io::Error::other("it is larger than it should be");
            if res.content_length().is_some_and(|n| n > max) {
                return Err(too_big());
            }
            let (mut buf, mut n) = (vec![0u8; 256 * 1024], 0);
            loop {
                let more = res.read(&mut buf)?;
                if more == 0 {
                    return Ok(());
                }
                n += more as u64;
                if n > max {
                    return Err(too_big());
                }
                out.write_all(&buf[..more])?;
                if !go_on(n) {
                    return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
                }
            }
        }
        Err(io::Error::other("it is sent on too often"))
    }

    /// 15 s: a token exchange is one short request, but slower than a `whoami`.
    fn post_form(&self, url: &str, form: &[(&str, &str)]) -> io::Result<Vec<u8>> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(15))
            // A token endpoint answers itself: never carry the form to wherever a redirect points.
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("open-vfx-studio")
            .build()
            .map_err(io::Error::other)?;
        let body = form_urlencoded::Serializer::new(String::new())
            .extend_pairs(form.iter())
            .finish();
        let mut res = client
            .post(url)
            .header("content-type", "application/x-www-form-urlencoded")
            .header("accept", "application/json")
            .body(body)
            .send()
            .map_err(io::Error::other)?;
        let status = res.status();
        let mut out = Vec::new();
        res.read_to_end(&mut out)?;
        if !status.is_success() {
            // Only the OAuth error code (RFC 6749 §5.2), never the body's other text.
            let code = serde_json::from_slice::<serde_json::Value>(&out)
                .ok()
                .and_then(|v| v["error"].as_str().map(str::to_string))
                .filter(|c| c.len() <= 64 && c.bytes().all(|b| b.is_ascii_graphic()));
            return Err(io::Error::other(match code {
                Some(c) => format!("{status}: {c}"),
                None => status.to_string(),
            }));
        }
        Ok(out)
    }

    /// Reads in 256 KB pieces, reporting the bytes so far against `Content-Length`.
    fn get_progress(
        &self,
        url: &str,
        progress: &(dyn Fn(u64, Option<u64>) + Send + Sync),
    ) -> io::Result<Vec<u8>> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(1800))
            .user_agent("open-vfx-studio")
            .build()
            .map_err(io::Error::other)?;
        let mut res = client.get(url).send().map_err(io::Error::other)?;
        if !res.status().is_success() {
            return Err(io::Error::other(format!("HTTP {}", res.status())));
        }
        let total = res.content_length();
        let mut out = Vec::with_capacity(total.unwrap_or(0) as usize);
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let n = res.read(&mut buf)?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n]);
            progress(out.len() as u64, total);
        }
        Ok(out)
    }
}

pub struct InstallDeps {
    pub spawner: Arc<dyn Spawner>,
    pub fetch: Arc<dyn Fetch>,
    /// The Node archive to fetch (`None`: this host's, from [`node_dist`]).
    pub node_dist: Option<NodeDist>,
}

impl InstallDeps {
    pub fn real(spawner: Arc<dyn Spawner>) -> InstallDeps {
        InstallDeps {
            spawner,
            fetch: Arc::new(HttpFetch),
            node_dist: None,
        }
    }
}

/// The name the studio shows for a built-in agent.
pub fn agent_label(agent: AgentChoice) -> &'static str {
    match agent {
        AgentChoice::Claude => "Claude Code",
        AgentChoice::Codex => "Codex",
        AgentChoice::Antigravity => "Antigravity",
        AgentChoice::Custom => "Custom agent",
    }
}

fn bad_gateway(code: &str, message: String) -> ApiError {
    ApiError::new(StatusCode::BAD_GATEWAY, code, message)
}

/// `node` (or `node.exe`) inside an unpacked release folder.
fn node_in(dir: &Path, windows: bool) -> PathBuf {
    if windows {
        dir.join("node.exe")
    } else {
        dir.join("bin").join("node")
    }
}

/// npm's CLI next to a Node executable, in the release layout (`node.exe` beside `node_modules`, or `bin/node` beside
/// `lib/node_modules`).
pub(crate) fn npm_cli_for(node: &Path) -> PathBuf {
    let parent = node.parent().unwrap_or(Path::new("."));
    let windows_layout = node
        .file_name()
        .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("node.exe"));
    let modules = if windows_layout {
        parent.join("node_modules")
    } else {
        parent
            .parent()
            .unwrap_or(parent)
            .join("lib")
            .join("node_modules")
    };
    modules.join("npm").join("bin").join("npm-cli.js")
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Entries of a tar stream into `dest`, refusing any that would land outside it.
fn untar(r: impl Read, dest: &Path) -> io::Result<()> {
    let mut t = tar::Archive::new(r);
    for entry in t.entries()? {
        let mut e = entry?;
        if !e.unpack_in(dest)? {
            return Err(io::Error::other("unsafe path in archive"));
        }
    }
    Ok(())
}

/// Unpacks `bytes` (a `.zip`, `.tar.gz` or `.tar.xz`) into `dest`; entries that would land outside `dest` are refused.
fn unpack(archive: &str, bytes: &[u8], dest: &Path) -> io::Result<()> {
    if archive.ends_with(".tar.xz") {
        std::fs::create_dir_all(dest)?;
        return untar(
            lzma_rust2::XzReader::new(io::Cursor::new(bytes), true),
            dest,
        );
    }
    std::fs::create_dir_all(dest)?;
    if archive.ends_with(".zip") {
        let mut z = zip::ZipArchive::new(io::Cursor::new(bytes)).map_err(io::Error::other)?;
        for i in 0..z.len() {
            let mut f = z.by_index(i).map_err(io::Error::other)?;
            let Some(rel) = f.enclosed_name() else {
                return Err(io::Error::other("unsafe path in archive"));
            };
            let out = dest.join(rel);
            if f.is_dir() {
                std::fs::create_dir_all(&out)?;
                continue;
            }
            if let Some(p) = out.parent() {
                std::fs::create_dir_all(p)?;
            }
            let mut buf = Vec::with_capacity(f.size() as usize);
            f.read_to_end(&mut buf)?;
            // Not flushed: a downloaded program, which can be installed again.
            std::fs::write(&out, buf)?;
        }
        Ok(())
    } else {
        untar(flate2::read::GzDecoder::new(io::Cursor::new(bytes)), dest)
    }
}

/// Downloads `url` and checks it against `sha256` (hex); a mismatch is 502 `DownloadFailed` and nothing is kept.
pub(crate) async fn download_verified(
    deps: &InstallDeps,
    url: &str,
    sha256: &str,
) -> ApiResult<Vec<u8>> {
    download_verified_with(deps, url, sha256, None).await
}

/// [`download_verified`], reporting the downloaded share (0..=1, at most once per whole percent) to `progress`.
pub(crate) async fn download_verified_with(
    deps: &InstallDeps,
    url: &str,
    sha256: &str,
    progress: Option<Progress>,
) -> ApiResult<Vec<u8>> {
    let fetch = deps.fetch.clone();
    let u = url.to_string();
    let bytes = tokio::task::spawn_blocking(move || {
        let last = std::sync::atomic::AtomicI64::new(-1);
        fetch.get_progress(&u, &|n, total| {
            let (Some(p), Some(t)) = (&progress, total.filter(|t| *t > 0)) else {
                return;
            };
            let pct = (n.min(t) * 100 / t) as i64;
            if last.swap(pct, std::sync::atomic::Ordering::Relaxed) != pct {
                p(pct as f64 / 100.0);
            }
        })
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| bad_gateway("DownloadFailed", format!("Could not download {url}: {e}")))?;
    let got = hex(&Sha256::digest(&bytes));
    if !got.eq_ignore_ascii_case(sha256) {
        return Err(bad_gateway(
            "DownloadFailed",
            format!("{url} did not match its checksum (got {got}); nothing was installed."),
        ));
    }
    Ok(bytes)
}

/// Unpacks `archive` (its folder `inner`) into `<runtime>/<target>`: beside it first, then moved in place (replacing
/// what was there), so a half-unpacked tool is never used.
pub(crate) async fn unpack_as(
    runtime: &Path,
    archive: &str,
    bytes: Vec<u8>,
    inner: &str,
    target: &str,
) -> io::Result<()> {
    let (rt, archive, inner, target) = (
        runtime.to_path_buf(),
        archive.to_string(),
        inner.to_string(),
        target.to_string(),
    );
    tokio::task::spawn_blocking(move || -> io::Result<()> {
        let tmp = rt.join(format!(".unpack-{}", crate::jobs::random_uuid()));
        let res = unpack(&archive, &bytes, &tmp).and_then(|()| {
            let dest = rt.join(&target);
            if dest.exists() {
                std::fs::remove_dir_all(&dest)?;
            }
            // Not flushed: as above.
            std::fs::rename(tmp.join(&inner), &dest)
        });
        let _ = std::fs::remove_dir_all(&tmp);
        res
    })
    .await
    .map_err(io::Error::other)?
}

/// The managed Node in `<home>/runtime`, downloaded and unpacked when missing. Returns its executable.
pub async fn ensure_node(
    home: &Path,
    deps: &InstallDeps,
    log: &(dyn Fn(String) + Sync),
) -> ApiResult<PathBuf> {
    let dist = match &deps.node_dist {
        Some(d) => d.clone(),
        None => node_dist(std::env::consts::OS, std::env::consts::ARCH).ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "AgentUnavailable",
                format!(
                    "Scene packages can't be installed on {} {}.",
                    std::env::consts::OS,
                    std::env::consts::ARCH
                ),
            )
        })?,
    };
    let windows = dist.archive.ends_with(".zip");
    let runtime = home.join("runtime");
    let node = node_in(&runtime.join(&dist.dir), windows);
    if node.is_file() {
        return Ok(node);
    }
    let url = format!("https://nodejs.org/dist/v{NODE_VERSION}/{}", dist.archive);
    log(format!("Downloading Node.js {NODE_VERSION}…"));
    let bytes = download_verified(deps, &url, &dist.sha256).await?;
    log(format!("Unpacking Node.js {NODE_VERSION}…"));
    unpack_as(&runtime, &dist.archive, bytes, &dist.dir, &dist.dir)
        .await
        .map_err(|e| ApiError::internal(format!("Could not unpack Node.js: {e}")))?;
    if !node.is_file() {
        return Err(ApiError::internal(format!(
            "Node.js was unpacked but {} is missing",
            node.display()
        )));
    }
    Ok(node)
}
