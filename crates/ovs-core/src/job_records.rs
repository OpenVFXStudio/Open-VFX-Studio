//! What became of a job, kept with its project: `generated/<job>.json`, beside the job's folder (which goes when the
//! job made nothing). The queue only remembers so many jobs, and only until OVS closes; `GET /api/jobs/{id}` (so
//! `get_job`) answers from here after that. Written as a job is asked for and as it ends, by one thread in that order.
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::jobs::{Job, JobState};
use crate::work::{Fate, fate};

/// The last lines of its log a record keeps: a failure's, and any other job's.
const LOG_FAILED: usize = 60;
const LOG: usize = 15;

/// The jobs worth a record: what makes something for the project. Not the previews' small ones, nor what is the
/// computer's (installs), nor what only answers a question.
pub fn kept(kind: &str) -> bool {
    let makes = !matches!(
        fate(kind),
        None | Some(Fate::FilesKept | Fate::StartsOver | Fate::ByItself)
    );
    makes && kind != "loudness"
}

fn file_of(project: &Path, id: &str) -> Option<PathBuf> {
    // The id comes from a request: only what a job's id looks like may name a file.
    let ok = id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    ok.then(|| project.join("generated").join(format!("{id}.json")))
}

enum Say {
    Write(PathBuf, Box<Job>),
    /// Everything said before this is written.
    Reached(SyncSender<()>),
}

/// The thread that writes the records (started by the first one).
#[derive(Clone, Default)]
pub struct Records {
    say: Arc<Mutex<Option<Sender<Say>>>>,
}

impl Records {
    /// Keeps `job` as it is now in the project in `project`. Returns at once.
    pub fn write(&self, project: &Path, job: &Job) {
        if !kept(&job.kind) {
            return;
        }
        let mut g = self.say.lock().unwrap_or_else(|p| p.into_inner());
        let say = g.get_or_insert_with(|| {
            let (tx, rx) = channel::<Say>();
            std::thread::spawn(move || {
                for s in rx {
                    match s {
                        Say::Write(project, job) => {
                            if let Err(e) = write(&project, &job) {
                                eprintln!(
                                    "warning: the record of job {} was not kept: {e}",
                                    job.id
                                );
                            }
                        }
                        Say::Reached(done) => {
                            let _ = done.send(());
                        }
                    }
                }
            });
            tx
        });
        let _ = say.send(Say::Write(project.to_path_buf(), Box::new(job.clone())));
    }

    /// Waits until the records said so far are written, `most` at the longest. Blocking.
    pub fn settled(&self, most: Duration) {
        let g = self.say.lock().unwrap_or_else(|p| p.into_inner());
        let Some(say) = g.clone() else { return };
        drop(g);
        let (tx, rx) = sync_channel(1);
        if say.send(Say::Reached(tx)).is_ok() {
            let _ = rx.recv_timeout(most);
        }
    }
}

fn write(project: &Path, job: &Job) -> std::io::Result<()> {
    // A project that went away is not begun anew.
    if !project.join("project.json").is_file() {
        return Ok(());
    }
    let Some(file) = file_of(project, &job.id) else {
        return Ok(());
    };
    let mut j = job.clone();
    let most = if j.state == JobState::Failed {
        LOG_FAILED
    } else {
        LOG
    };
    j.log.drain(..j.log.len().saturating_sub(most));
    for l in &mut j.log {
        *l = without_secrets(l);
    }
    j.error = j.error.map(|e| without_secrets(&e));
    j.eta_sec = None;
    ovs_disk::write_whole(&file, serde_json::to_vec_pretty(&j)?)
}

/// The job `id` of the project in `project`, as its record says; one OVS closed on is said to have failed. Blocking.
pub fn read(project: &Path, id: &str) -> Option<Job> {
    let bytes = std::fs::read(file_of(project, id)?).ok()?;
    let mut j: Job = serde_json::from_slice(&bytes).ok()?;
    if j.id != id {
        return None;
    }
    if j.state.is_live() {
        j.state = JobState::Failed;
        j.error_code = Some("Interrupted".into());
        j.error = Some(if j.kind == "render" {
            "OVS ended before this render did. Its finished part is kept: it can go on from there (export_queue lists it \
             under interrupted; the Jobs tab offers it to the user)."
                .into()
        } else {
            "OVS ended before this job did, so it made nothing. Start it again.".into()
        });
    }
    Some(j)
}

/// `s` without what signs somebody in: tokens by their usual beginnings, what follows `Bearer`, and the query of a web
/// address (a signed download link is one).
pub fn without_secrets(s: &str) -> String {
    const STARTS: [&str; 8] = [
        "hf_",
        "sk-",
        "sk_",
        "ghp_",
        "github_pat_",
        "gho_",
        "AIza",
        "fal_",
    ];
    let word = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.';
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    let mut before = ' ';
    while let Some(c) = rest.chars().next() {
        let fresh = !before.is_ascii_alphanumeric();
        let len_of = |t: &str, f: &dyn Fn(char) -> bool| t.find(|c: char| !f(c)).unwrap_or(t.len());
        if fresh && STARTS.iter().any(|p| rest.starts_with(p)) {
            let n = len_of(rest, &word);
            if n >= 16 {
                out.push('…');
                rest = &rest[n..];
                before = ' ';
                continue;
            }
        }
        let named = ["bearer ", "token=", "api_key=", "apikey="];
        let is = |p: &&str| {
            rest.get(..p.len())
                .is_some_and(|h| h.eq_ignore_ascii_case(p))
        };
        if fresh && let Some(n) = named.iter().find(|p| is(p)).map(|p| p.len()) {
            let gone = len_of(&rest[n..], &|c| !c.is_whitespace() && c != '&' && c != '"');
            out.push_str(&rest[..n]);
            out.push('…');
            rest = &rest[n + gone..];
            before = ' ';
            continue;
        }
        if fresh && (rest.starts_with("https://") || rest.starts_with("http://")) {
            let end = len_of(rest, &|c| !c.is_whitespace() && !"\"'<>)".contains(c));
            let url = &rest[..end];
            match url.find('?') {
                Some(q) => {
                    out.push_str(&url[..q]);
                    out.push_str("?…");
                }
                None => out.push_str(url),
            }
            rest = &rest[end..];
            before = ' ';
            continue;
        }
        out.push(c);
        before = c;
        rest = &rest[c.len_utf8()..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_says_no_secret() {
        for (s, want) in [
            (
                "no secret here: task-force_1",
                "no secret here: task-force_1",
            ),
            ("login hf_abcdEFGH1234567890 failed", "login … failed"),
            (
                "Authorization: Bearer abc.def-1\nnext",
                "Authorization: Bearer …\nnext",
            ),
            (
                "GET https://cdn.x.co/a/b.bin?X-Amz-Signature=12&e=3 → 403",
                "GET https://cdn.x.co/a/b.bin?… → 403",
            ),
            ("token=abc&x=1", "token=…&x=1"),
            ("파일 C:\\영상\\a.mp4", "파일 C:\\영상\\a.mp4"),
        ] {
            assert_eq!(without_secrets(s), want);
        }
    }

    #[test]
    fn only_a_jobs_id_names_a_record() {
        let p = Path::new("p");
        assert!(file_of(p, &crate::jobs::random_uuid()).is_some());
        for id in ["", "..", "../../../../../../../../project.json12", "a/b"] {
            assert!(file_of(p, id).is_none(), "{id}");
        }
    }

    #[test]
    fn what_makes_something_for_the_project_is_kept() {
        for k in [
            "generate",
            "pipeline",
            "render",
            "vfx-mask",
            "control-make",
            "chain",
        ] {
            assert!(kept(k), "{k}");
        }
        for k in [
            "proxy",
            "thumbs",
            "loudness",
            "install-model",
            "vfx-find",
            "agent-model",
        ] {
            assert!(!kept(k), "{k}");
        }
    }
}
