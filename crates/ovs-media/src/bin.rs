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
    find_in(&std::env::var_os("PATH")?, name)
}

/// `name` in the folders of `paths`. A relative one (`.`, an empty one) is left out: it would be the folder OVS was started
/// from, whatever lies there.
fn find_in(paths: &std::ffi::OsStr, name: &str) -> Option<PathBuf> {
    let names: Vec<String> = if cfg!(windows) && Path::new(name).extension().is_none() {
        vec![format!("{name}.exe"), name.to_string()]
    } else {
        vec![name.to_string()]
    };
    std::env::split_paths(paths)
        .filter(|dir| dir.is_absolute())
        .find_map(|dir| names.iter().map(|n| dir.join(n)).find(|p| p.is_file()))
}

fn exe(tool: &str) -> String {
    if cfg!(windows) {
        format!("{tool}.exe")
    } else {
        tool.to_string()
    }
}

/// The ffmpeg the app ships: `ffmpeg/bin/<tool>` in the folder of the `ovs` program (the installed app's `resources`).
pub fn shipped_tool(exe_dir: &Path, tool: &str) -> PathBuf {
    exe_dir.join("ffmpeg").join("bin").join(exe(tool))
}

fn shipped(tool: &str) -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    Some(shipped_tool(me.parent()?, tool))
}

/// Where versions up to 0.1.9 put the ffmpeg they downloaded: `<OVS home>/runtime/ffmpeg/bin/<tool>`. Used while there
/// is no shipped one; OVS never removes it (other programs and scripts may call it).
pub fn managed_tool(ovs_home: &Path, tool: &str) -> PathBuf {
    ovs_home
        .join("runtime")
        .join("ffmpeg")
        .join("bin")
        .join(exe(tool))
}

/// The OVS home: env `OVS_HOME`, else `~/.ovs` (as `ovs_core::session::ovs_home`).
fn ovs_home() -> PathBuf {
    match std::env::var_os("OVS_HOME") {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => std::env::home_dir().unwrap_or_default().join(".ovs"),
    }
}

/// Pure tool resolution: an env override (a path, or a bare name looked up on PATH), else the first of OVS's own copies
/// (`own`) that exists, else `tool` on PATH. A set-but-missing override is an error (never silently falls back).
pub fn resolve_tool(
    tool: &str,
    env_value: Option<&str>,
    own: &[PathBuf],
    path_lookup: &dyn Fn(&str) -> Option<PathBuf>,
) -> Result<PathBuf> {
    let missing = || MediaError::MissingTool {
        tool: tool.to_string(),
    };
    if env_value.filter(|v| !v.is_empty()).is_none()
        && let Some(own) = own.iter().find(|p| p.is_file())
    {
        return Ok(own.clone());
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
    let own: Vec<PathBuf> = shipped(tool)
        .into_iter()
        .chain([managed_tool(&ovs_home(), tool)])
        .collect();
    resolve_tool(
        tool,
        std::env::var(var).ok().as_deref(),
        &own,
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
    fn only_whole_paths_on_path_are_looked_in() {
        // The tests run in the crate's folder: "src" and "." are there.
        let relative = std::env::join_paths(["src", ".", ""]).unwrap();
        assert_eq!(find_in(&relative, "lib.rs"), None);
        assert_eq!(find_in(&relative, "Cargo.toml"), None);
        let whole = std::path::absolute("src").unwrap();
        let paths = std::env::join_paths([Path::new("src"), &whole]).unwrap();
        assert_eq!(find_in(&paths, "lib.rs"), Some(whole.join("lib.rs")));
    }

    #[test]
    fn env_override_pointing_at_a_missing_file_is_missing_tool() {
        let e = resolve_tool(
            "ffmpeg",
            Some("C:/definitely/not/here/ffmpeg.exe"),
            &[],
            &no_path,
        )
        .unwrap_err();
        assert!(matches!(&e, MediaError::MissingTool { tool } if tool == "ffmpeg"));
        assert!(e.to_string().starts_with("ffmpeg not found"), "{e}");
    }

    #[test]
    fn env_override_to_an_existing_file_wins_over_path() {
        let me = std::env::current_exe().unwrap();
        let got = resolve_tool("ffmpeg", Some(me.to_str().unwrap()), &[], &|_| {
            Some(PathBuf::from("zzz"))
        })
        .unwrap();
        assert_eq!(got, me);
    }

    #[test]
    fn unset_or_empty_env_falls_back_to_path_then_errors() {
        let hit = |n: &str| (n == "ffprobe").then(|| PathBuf::from("/bin/ffprobe"));
        assert_eq!(
            resolve_tool("ffprobe", None, &[], &hit).unwrap(),
            PathBuf::from("/bin/ffprobe")
        );
        assert_eq!(
            resolve_tool("ffprobe", Some(""), &[], &hit).unwrap(),
            PathBuf::from("/bin/ffprobe")
        );
        assert!(matches!(
            resolve_tool("ffmpeg", None, &[], &hit),
            Err(MediaError::MissingTool { .. })
        ));
    }

    /// The user's override, then the ffmpeg shipped beside `ovs`, then the copy an earlier version downloaded, then PATH.
    #[test]
    fn the_shipped_copy_comes_after_the_override_and_before_the_old_one_and_path() {
        let dir = std::env::temp_dir().join(format!("ovs-ffmpeg 순서-{}", fastrand::u64(..)));
        let (shipped, old) = (
            shipped_tool(&dir.join("resources"), "ffmpeg"),
            managed_tool(&dir.join("home"), "ffmpeg"),
        );
        let on_path = |_: &str| Some(PathBuf::from("/usr/bin/ffmpeg"));
        let own = [shipped.clone(), old.clone()];
        let got = |env: Option<&str>| resolve_tool("ffmpeg", env, &own, &on_path);
        assert_eq!(got(None).unwrap(), PathBuf::from("/usr/bin/ffmpeg"));
        for p in [&old, &shipped] {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "").unwrap();
            assert_eq!(&got(None).unwrap(), p);
        }
        let me = std::env::current_exe().unwrap();
        assert_eq!(got(Some(me.to_str().unwrap())).unwrap(), me);
        assert!(
            got(Some("/no/such/ffmpeg")).is_err(),
            "an override that is missing is an error, never a silent fallback"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_shipped_copy_lies_in_ffmpeg_bin_beside_the_program() {
        let res = Path::new("C:/Test/Open VFX Studio/resources");
        let exe = if cfg!(windows) {
            "ffprobe.exe"
        } else {
            "ffprobe"
        };
        assert_eq!(
            shipped_tool(res, "ffprobe"),
            res.join("ffmpeg").join("bin").join(exe)
        );
    }

    #[test]
    fn a_missing_ffmpeg_says_what_to_do() {
        let e = resolve_tool("ffmpeg", None, &[], &no_path).unwrap_err();
        assert_eq!(
            e.to_string(),
            "ffmpeg not found. The installed app has its own: install Open VFX Studio again. If you built it yourself, install ffmpeg or set OVS_FFMPEG to one you have."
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
            resolve_tool("ffmpeg", Some("my-ffmpeg"), &[], &hit).unwrap(),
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
