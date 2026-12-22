use crate::stall::{STALL_LIMIT, stalled};
use crate::{CancellationToken, MediaError, Result};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;

/// Called with 0..1 while running.
pub type ProgressFn = Box<dyn FnMut(f64) + Send + Sync>;

#[derive(Default)]
pub struct RunOpts {
    /// Needs `duration_sec` (ffmpeg `-progress pipe:1`).
    pub on_progress: Option<ProgressFn>,
    pub duration_sec: Option<f64>,
    pub cancel: Option<CancellationToken>,
    /// How long it may do nothing (no CPU use, its output not growing) before it is ended with
    /// [`MediaError::Stalled`]; default [`STALL_LIMIT`].
    pub stall_limit: Option<Duration>,
}

#[derive(Debug, Clone, Default)]
pub struct RunOutput {
    pub stdout: String,
    pub stderr: String,
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    let names: Vec<String> = if cfg!(windows) && Path::new(name).extension().is_none() {
        vec![format!("{name}.exe"), name.to_string()]
    } else {
        vec![name.to_string()]
    };
    std::env::split_paths(&paths)
        .find_map(|dir| names.iter().map(|n| dir.join(n)).find(|p| p.is_file()))
}

/// Where OVS keeps its own ffmpeg build: `<OVS home>/runtime/ffmpeg/bin/<tool>` (the core installs it there).
pub fn managed_tool(ovs_home: &Path, tool: &str) -> PathBuf {
    let exe = if cfg!(windows) {
        format!("{tool}.exe")
    } else {
        tool.to_string()
    };
    ovs_home
        .join("runtime")
        .join("ffmpeg")
        .join("bin")
        .join(exe)
}

/// The OVS home: env `OVS_HOME`, else `~/.ovs` (as `ovs_core::session::ovs_home`).
fn ovs_home() -> PathBuf {
    match std::env::var_os("OVS_HOME") {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => std::env::home_dir().unwrap_or_default().join(".ovs"),
    }
}

/// Pure tool resolution: an env override (a path, or a bare name looked up on PATH), else OVS's own copy (`managed`,
/// when that file exists), else `tool` on PATH. A set-but-missing override is an error (never silently falls back).
pub fn resolve_tool(
    tool: &str,
    env_value: Option<&str>,
    managed: Option<&Path>,
    path_lookup: &dyn Fn(&str) -> Option<PathBuf>,
) -> Result<PathBuf> {
    let missing = || MediaError::MissingTool {
        tool: tool.to_string(),
    };
    if env_value.filter(|v| !v.is_empty()).is_none()
        && let Some(own) = managed.filter(|m| m.is_file())
    {
        return Ok(own.to_path_buf());
    }
    match env_value.filter(|v| !v.is_empty()) {
        Some(v) => {
            let p = Path::new(v);
            if p.components().count() > 1 || p.is_absolute() {
                if p.is_file() {
                    Ok(p.to_path_buf())
                } else {
                    Err(missing())
                }
            } else {
                path_lookup(v).ok_or_else(missing)
            }
        }
        None => path_lookup(tool).ok_or_else(missing),
    }
}

fn resolve_env(tool: &str, var: &str) -> Result<PathBuf> {
    let own = managed_tool(&ovs_home(), tool);
    resolve_tool(
        tool,
        std::env::var(var).ok().as_deref(),
        Some(&own),
        &find_on_path,
    )
}

pub fn ffmpeg_path() -> Result<PathBuf> {
    resolve_env("ffmpeg", "OVS_FFMPEG")
}

pub fn ffprobe_path() -> Result<PathBuf> {
    resolve_env("ffprobe", "OVS_FFPROBE")
}

fn tool_name(bin: &Path) -> String {
    bin.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

async fn read_all<R: tokio::io::AsyncRead + Unpin>(mut r: R, cap_tail: bool) -> String {
    let mut buf = Vec::new();
    let _ = r.read_to_end(&mut buf).await;
    if cap_tail && buf.len() > 1_000_000 {
        buf.drain(..buf.len() - 500_000);
    }
    String::from_utf8_lossy(&buf).into_owned()
}

/// Parses ffmpeg `-progress` lines; `out_time_us` and `out_time_ms` are both microseconds.
fn progress_frac(line: &str, duration: f64) -> Option<f64> {
    if line == "progress=end" {
        return Some(1.0);
    }
    let v = line
        .strip_prefix("out_time_us=")
        .or_else(|| line.strip_prefix("out_time_ms="))?;
    let n: i64 = v.trim().parse().ok()?;
    Some((n as f64 / 1e6 / duration).clamp(0.0, 1.0))
}

/// Input options for a source read through filters: the filters stay as they were built when the source's pictures
/// change part-way (another colour tag, another size: they are converted to the first ones). Otherwise ffmpeg builds
/// the whole graph again there, and what its filters held or counted, for every input, is lost: a layer jumps in time,
/// a thumbnail sheet or a reversed piece loses the frames before the change. A file joined from parts can do this.
pub const KEEP_FILTERS: [&str; 2] = ["-reinit_filter:v", "0"];

/// What of a source changed part-way so that ffmpeg built its filters again, as it says in `stderr` (at its default
/// log level): `"picture"` (also a change on the GPU, or of the rotation) before `"sound"`. None: it built them once.
pub fn rebuilt_filters(stderr: &str) -> Option<&'static str> {
    let mut found = None;
    for (_, why) in stderr
        .lines()
        .filter_map(|l| l.split_once("Reconfiguring filter graph because "))
    {
        if !why.starts_with("audio") {
            return Some("picture");
        }
        found = Some("sound");
    }
    found
}

/// Runs a binary with an argument list (never a shell string, so spaces and Korean paths are safe).
/// The child gets no stdin: ffmpeg given a pipe that this process is reading hangs on Windows (its keyboard check waits
/// for that read). Dropping the future (or cancelling the token) kills the child, and so does a stall
/// ([`RunOpts::stall_limit`]; the last argument is taken as its output file).
pub async fn run(bin: &Path, args: &[OsString], mut opts: RunOpts) -> Result<RunOutput> {
    if opts.cancel.as_ref().is_some_and(|c| c.is_cancelled()) {
        return Err(MediaError::Cancelled);
    }
    let duration = opts.duration_sec.filter(|d| *d > 0.0);
    let want_progress = opts.on_progress.is_some() && duration.is_some();
    let mut cmd = Command::new(bin);
    if want_progress {
        cmd.args(["-progress", "pipe:1", "-nostats"]);
    }
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(crate::platform::CREATE_NO_WINDOW);
    let mut child = cmd.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            MediaError::MissingTool {
                tool: tool_name(bin),
            }
        } else {
            e.into()
        }
    })?;
    crate::started::note(bin, child.id());
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");

    let progress_cb = if want_progress {
        opts.on_progress.take()
    } else {
        None
    };
    let out_fut = async move {
        match (progress_cb, duration) {
            (Some(mut cb), Some(dur)) => {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Some(f) = progress_frac(line.trim_end(), dur) {
                        cb(f);
                    }
                }
                String::new()
            }
            _ => read_all(stdout, false).await,
        }
    };
    let limit = opts.stall_limit.unwrap_or(STALL_LIMIT);
    let stall = stalled(child.id(), args.last().map(PathBuf::from), limit);
    let cancelled = async {
        match &opts.cancel {
            Some(tok) => tok.cancelled().await,
            None => std::future::pending().await,
        }
    };
    let work = async { tokio::join!(out_fut, read_all(stderr, true), child.wait()) };
    // Leaving here drops `work`; kill_on_drop reaps the child.
    let (stdout, stderr, status) = tokio::select! {
        r = work => r,
        () = cancelled => return Err(MediaError::Cancelled),
        () = stall => {
            return Err(MediaError::Stalled {
                tool: tool_name(bin),
                limit,
            });
        }
    };
    let status = status?;
    if status.success() {
        Ok(RunOutput { stdout, stderr })
    } else {
        let chars: Vec<char> = stderr.chars().collect();
        let tail: String = chars[chars.len().saturating_sub(2000)..].iter().collect();
        Err(MediaError::Failed {
            bin: bin.display().to_string(),
            code: status
                .code()
                .map_or_else(|| "signal".into(), |c| c.to_string()),
            stderr_tail: tail,
        })
    }
}

/// Convenience for building argument lists.
pub(crate) fn os<S: Into<OsString>>(s: S) -> OsString {
    s.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_path(_: &str) -> Option<PathBuf> {
        None
    }

    #[test]
    fn env_override_pointing_at_a_missing_file_is_missing_tool() {
        let e = resolve_tool(
            "ffmpeg",
            Some("C:/definitely/not/here/ffmpeg.exe"),
            None,
            &no_path,
        )
        .unwrap_err();
        assert!(matches!(&e, MediaError::MissingTool { tool } if tool == "ffmpeg"));
        assert!(e.to_string().starts_with("ffmpeg not found"), "{e}");
    }

    #[test]
    fn env_override_to_an_existing_file_wins_over_path() {
        let me = std::env::current_exe().unwrap();
        let got = resolve_tool("ffmpeg", Some(me.to_str().unwrap()), None, &|_| {
            Some(PathBuf::from("zzz"))
        })
        .unwrap();
        assert_eq!(got, me);
    }

    #[test]
    fn unset_or_empty_env_falls_back_to_path_then_errors() {
        let hit = |n: &str| (n == "ffprobe").then(|| PathBuf::from("/bin/ffprobe"));
        assert_eq!(
            resolve_tool("ffprobe", None, None, &hit).unwrap(),
            PathBuf::from("/bin/ffprobe")
        );
        assert_eq!(
            resolve_tool("ffprobe", Some(""), None, &hit).unwrap(),
            PathBuf::from("/bin/ffprobe")
        );
        assert!(matches!(
            resolve_tool("ffmpeg", None, None, &hit),
            Err(MediaError::MissingTool { .. })
        ));
    }

    /// OVS's own copy (installed in `<OVS home>/runtime/ffmpeg`) comes after the user's override, before PATH.
    #[test]
    fn ovs_own_copy_beats_path_and_loses_to_the_override() {
        let own = std::env::current_exe().unwrap(); // an existing file
        let on_path = |_: &str| Some(PathBuf::from("/usr/bin/ffmpeg"));
        assert_eq!(
            resolve_tool("ffmpeg", None, Some(&own), &on_path).unwrap(),
            own
        );
        assert_eq!(
            resolve_tool("ffmpeg", Some("/usr/bin/ffmpeg"), Some(&own), &|_| None)
                .unwrap_err()
                .to_string(),
            "ffmpeg not found. Open VFX Studio downloads its own copy when it starts (see Jobs); or set OVS_FFMPEG to one you have.",
            "an override that is missing is an error, never a silent fallback"
        );
        let gone = Path::new("C:/no/such/ovs/runtime/ffmpeg/bin/ffmpeg.exe");
        assert_eq!(
            resolve_tool("ffmpeg", None, Some(gone), &on_path).unwrap(),
            PathBuf::from("/usr/bin/ffmpeg"),
            "not installed yet: PATH"
        );
    }

    #[test]
    fn ovs_own_copy_lives_in_the_ovs_home_runtime_folder() {
        let home = Path::new("C:/u/.ovs 홈");
        let exe = if cfg!(windows) {
            "ffprobe.exe"
        } else {
            "ffprobe"
        };
        assert_eq!(
            managed_tool(home, "ffprobe"),
            home.join("runtime").join("ffmpeg").join("bin").join(exe)
        );
    }

    #[test]
    fn bare_name_override_is_looked_up_on_path() {
        let hit = |n: &str| (n == "my-ffmpeg").then(|| PathBuf::from("/x/my-ffmpeg"));
        assert_eq!(
            resolve_tool("ffmpeg", Some("my-ffmpeg"), None, &hit).unwrap(),
            PathBuf::from("/x/my-ffmpeg")
        );
    }

    #[test]
    fn progress_lines_parse() {
        assert_eq!(progress_frac("out_time_us=2500000", 5.0), Some(0.5));
        assert_eq!(progress_frac("out_time_ms=9000000", 5.0), Some(1.0));
        assert_eq!(progress_frac("out_time_us=-5", 5.0), Some(0.0));
        assert_eq!(progress_frac("progress=end", 5.0), Some(1.0));
        assert_eq!(progress_frac("fps=30", 5.0), None);
    }
}
