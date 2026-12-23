//! Model files that their makers publish in a GitHub release and not on Hugging Face (spec: Open-VFX-Studio-dev
//! specs/2026-12-23-model-connections-design.md). Only an entry of the signed list, or a recipe OVS brings, may name
//! them (`releases`), each with its address, size and SHA-256.
//!
//! - They come over https from github.com, which may send the download on to its own store and nowhere else ([`may`]);
//!   no account, token or cookie goes along.
//! - A file gets its name only once its SHA-256 is the entry's, and is looked at again before each run ([`look`]).
//! - They are kept as `files/<sha256>/<name>` beside the Hugging Face cache ([`super::folder::Layout`]): two models that
//!   name the same file share it, and it goes with the last of them. What uses a file is told by its [`key`], which is
//!   where a repository's name stands otherwise (`install::repos_of`, [`super::storage`]).
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::checked::{self, Hashes};
use super::folder_move::PART;
use super::recipe::Recipe;
use super::{Models, Paths, registry};
use crate::agent_install::Fetch;
use crate::jobs::{JobCtx, JobError};

const SITE: &str = "https://github.com/";
/// Where GitHub keeps what is in a release.
const STORE: &str = "https://release-assets.githubusercontent.com/";
/// Before a file's SHA-256 in its [`key`]. No repository's name has a colon.
const KEY: &str = "sha256:";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseFile {
    /// `https://github.com/<owner>/<repo>/releases/download/<tag>/<name>`
    pub url: String,
    /// In bytes: no more than this is read.
    pub size: u64,
    pub sha256: String,
}

impl ReleaseFile {
    /// Owner, repository, tag and file name; `None`: the address is not one of a release's file.
    fn parts(&self) -> Option<[&str; 4]> {
        // Nothing that could be read as another host, another path or a query.
        let plain = |s: &str| {
            !s.is_empty()
                && !s.starts_with('.')
                && !s.ends_with('.')
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.+".contains(&c))
        };
        let p: Vec<&str> = self.url.strip_prefix(SITE)?.split('/').collect();
        match p[..] {
            [owner, repo, "releases", "download", tag, name]
                if [owner, repo, tag, name].into_iter().all(plain) =>
            {
                Some([owner, repo, tag, name])
            }
            _ => None,
        }
    }

    pub fn name(&self) -> &str {
        self.parts().map_or("", |[.., name]| name)
    }

    /// The release's page, for people.
    pub fn page(&self) -> Option<String> {
        self.parts()
            .map(|[owner, repo, tag, _]| format!("{SITE}{owner}/{repo}/releases/tag/{tag}"))
    }

    pub(super) fn key(&self) -> String {
        format!("{KEY}{}", self.sha256)
    }

    fn at(&self, paths: &Paths) -> PathBuf {
        let files = paths.downloads().files;
        files.join(&self.sha256).join(self.name())
    }
}

/// What is wrong with a recipe's `releases`.
pub fn check(list: &[ReleaseFile]) -> Result<(), String> {
    for (i, f) in list.iter().enumerate() {
        if f.parts().is_none() {
            return Err(format!(
                "{} is not the address of a file in a GitHub release (https://github.com/<owner>/<repo>/releases/download/<tag>/<name>)",
                f.url
            ));
        }
        if !is_sha256(&f.sha256) || f.size == 0 {
            return Err(format!("{} has no SHA-256 or no size", f.name()));
        }
        if list[..i].iter().any(|x| x.name() == f.name()) {
            return Err(format!("two files are called {}", f.name()));
        }
    }
    Ok(())
}

pub(super) fn is_sha256(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Whether a download may ask `url`: the first address (`hop` 0) is GitHub's, each it is sent on to is GitHub's store's.
pub fn may(hop: usize, url: &str) -> bool {
    url.starts_with(if hop == 0 { SITE } else { STORE })
}

/// The page of `r` where no Hugging Face repository has one.
pub fn page_of(r: &Recipe) -> Option<String> {
    r.releases.first().and_then(ReleaseFile::page)
}

/// The folder of the file with this [`key`]; `None`: it is the name of a repository.
pub(super) fn folder_of(paths: &Paths, key: &str) -> Option<PathBuf> {
    // Nothing but a SHA-256: an empty name would be the folder of them all.
    let sha = key.strip_prefix(KEY).filter(|s| is_sha256(s))?;
    Some(paths.downloads().files.join(sha))
}

/// The [`key`] of a folder in `files`, by its name.
pub(super) fn key_of(folder: &str) -> String {
    format!("{KEY}{folder}")
}

/// The files of `r` are there, by their size. ([`look`] reads them.)
pub(super) fn there(paths: &Paths, r: &Recipe) -> bool {
    r.releases
        .iter()
        .all(|f| size_at(&f.at(paths)) == Some(f.size))
}

/// How much of them is there.
pub(super) fn bytes_there(paths: &Paths, r: &Recipe) -> u64 {
    let there = |f: &ReleaseFile| size_at(&f.at(paths)).filter(|n| *n == f.size);
    r.releases.iter().filter_map(there).sum()
}

/// Its size, when it is a file and no link.
fn size_at(p: &Path) -> Option<u64> {
    let m = std::fs::symlink_metadata(p).ok()?;
    m.is_file().then_some(m.len())
}

/// Whether `file` is `f`. One that is not there is not.
fn right(
    hashes: &Hashes,
    file: &Path,
    f: &ReleaseFile,
    stopped: checked::Stopped<'_>,
) -> io::Result<bool> {
    Ok(size_at(file) == Some(f.size) && checked::sha_at(hashes, file, stopped)? == f.sha256)
}

fn refused(code: &str, message: String) -> JobError {
    JobError::Refused {
        code: code.into(),
        message,
        url: None,
        settings: None,
    }
}

/// Before a run: every file is the entry's, wherever the models are kept. One that is not goes, so that the model counts
/// as not installed and Install fetches it.
pub(super) async fn look(m: &Models, r: &Recipe) -> Result<(), JobError> {
    if r.releases.is_empty() {
        return Ok(());
    }
    let (paths, hashes, files) = (m.paths.clone(), m.hashes.clone(), r.releases.clone());
    let wrong = tokio::task::spawn_blocking(move || {
        for f in &files {
            let at = f.at(&paths);
            if !right(&hashes, &at, f, &|| false)? {
                let _ = std::fs::remove_file(&at);
                return Ok(Some(at));
            }
        }
        Ok::<_, io::Error>(None)
    });
    let wrong = wrong
        .await
        .map_err(JobError::failed)?
        .map_err(|e| JobError::failed(format!("The files of {} do not read: {e}", r.name)))?;
    let Some(p) = wrong else {
        return Ok(());
    };
    Err(refused(
        checked::NOT_CHECKED,
        format!(
            "{} was not started: {} is missing or was changed. Install the model again to fetch it.",
            r.name,
            p.display()
        ),
    ))
}

/// Fetches the files of `r` that are not there. The bar goes through `span`.
pub(super) async fn fetch(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    span: (f64, f64),
) -> Result<(), JobError> {
    if r.releases.is_empty() {
        return Ok(());
    }
    // A model from a search or an agent is asked of the person by its Hugging Face repositories: it cannot bring others.
    if r.source.is_some() {
        return Err(JobError::failed(format!(
            "{} names files from a GitHub release, which only a model of OVS's own list may.",
            r.name
        )));
    }
    check(&r.releases).map_err(JobError::failed)?;
    for (sha, why) in m.blocked() {
        if let Some(f) = r.releases.iter().find(|f| f.sha256 == sha) {
            return Err(refused(
                "ModelBlocked",
                format!(
                    "{} was not installed: the list blocks {} ({why})",
                    r.name,
                    f.name()
                ),
            ));
        }
    }
    let all: u64 = r.releases.iter().map(|f| f.size).sum();
    let mut before = 0;
    for f in &r.releases {
        let (get, paths, hashes, ctx, f) = (
            m.fetch.clone(),
            m.paths.clone(),
            m.hashes.clone(),
            ctx.clone(),
            f.clone(),
        );
        let size = f.size;
        let done = tokio::task::spawn_blocking(move || {
            let go_on = |n: u64| {
                let part = (before + n) as f64 / all as f64;
                ctx.progress(span.0 + (span.1 - span.0) * part);
                !ctx.is_cancelled()
            };
            let done = one(get.as_ref(), &paths, &hashes, &f, &go_on);
            done.map_err(|e| match e {
                _ if ctx.is_cancelled() => JobError::Cancelled,
                Some(e) => JobError::failed(format!("Could not download {}: {e}", f.url)),
                None => refused(
                    "ModelDownloadDiffers",
                    format!(
                        "It was not installed: what GitHub has as {} is not the file it was tried with. Nothing of it was kept.",
                        f.name()
                    ),
                ),
            })
        });
        done.await.map_err(JobError::failed)??;
        before += size;
    }
    Ok(())
}

/// Fetches one file unless it is there. `Err(None)`: another file came.
fn one(
    get: &dyn Fetch,
    paths: &Paths,
    hashes: &Hashes,
    f: &ReleaseFile,
    go_on: &(dyn Fn(u64) -> bool + Send + Sync),
) -> Result<(), Option<io::Error>> {
    let file = f.at(paths);
    if right(hashes, &file, f, &|| !go_on(0)).map_err(Some)? {
        return Ok(());
    }
    let dir = file.parent().unwrap_or(Path::new("."));
    let part = dir.join(format!("{}{PART}", f.name()));
    let came = (|| {
        std::fs::create_dir_all(dir)?;
        let _ = std::fs::remove_file(&file);
        let mut to = Hashing {
            // Not flushed: `publish` does it, once the bytes are right.
            file: std::fs::File::create(&part)?,
            sha: Sha256::new(),
        };
        get.get_into(&f.url, &may, f.size, &mut to, go_on)?;
        Ok(registry::hex(&to.sha.finalize()) == f.sha256)
    })();
    let done = match came {
        Ok(true) => ovs_disk::publish(&part, &file).map_err(Some),
        Ok(false) => Err(None),
        Err(e) => Err(Some(e)),
    };
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
        let _ = std::fs::remove_dir(dir); // only when nothing else is in it
    }
    done
}

struct Hashing {
    file: std::fs::File,
    sha: Sha256,
}

impl io::Write for Hashing {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let n = self.file.write(b)?;
        self.sha.update(&b[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}
