//! Generic child-process launching, shared by the background agent (Send to agent), the detached headless core
//! (R36) and later sidecars. No shell is ever involved:
//!
//! - the program is resolved through `which` (PATH + PATHEXT, so an npm `claude.cmd` shim is found on Windows);
//! - arguments stay separate, so Rust std's quoting applies, including its batch-file escaping when the resolved
//!   program is a `.cmd`/`.bat` (spaces, `"`, `&` arrive intact);
//! - Windows: `CREATE_NO_WINDOW` for attached children, `DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP` for detached ones;
//! - attached children are killed when their handle is dropped (`kill_on_drop`); a cancelled run (`run_to_end`) kills
//!   the whole tree (Windows: `taskkill /T /F` first, so a `.cmd` shim's node grandchild goes too).
//!
//! [`Spawner`] is the seam tests use to fake a child (stdout/stderr streams, exit code, kill).
use std::ffi::{OsStr, OsString};
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

#[cfg(windows)]
use ovs_media::platform::CREATE_NO_WINDOW;
#[cfg(windows)]
const DETACHED_PROCESS: u32 = 0x0000_0008;
#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

/// What to run. `program` is a name looked up on PATH (or `path_env`), or a path (relative paths resolve against
/// `cwd`). Its `Debug` hides the value of a token or key in `env` (a name ending in `TOKEN` or `KEY`).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SpawnSpec {
    pub program: OsString,
    pub args: Vec<OsString>,
    /// Working directory of the child (default: the caller's).
    pub cwd: Option<PathBuf>,
    /// Extra environment variables (added to the inherited environment).
    pub env: Vec<(OsString, OsString)>,
    /// Environment variables taken away from the inherited environment (a token the user's shell has).
    pub env_remove: Vec<OsString>,
    /// The PATH used to resolve `program` (default: env `PATH`). Not passed to the child.
    pub path_env: Option<OsString>,
    /// Give the child a stdin pipe ([`Spawned::stdin`]) instead of a closed stdin (the default).
    pub stdin_piped: bool,
    /// The core's own work, which must not outlive it: noted, so that the next core ends it should this one be ended by
    /// force ([`ovs_media::started`]). Never an agent, an installer or anything meant to go on.
    pub noted: bool,
    /// The OVS home whose AI models it uses: [`spawn_with`] starts it only while they are there, hands it their place
    /// (`HF_HOME`) and keeps them from being moved until it is gone ([`crate::models::folder`]).
    pub models_home: Option<PathBuf>,
}

impl std::fmt::Debug for SpawnSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let env: Vec<(&OsStr, &OsStr)> = self
            .env
            .iter()
            .map(|(k, v)| {
                let name = k.to_string_lossy().to_ascii_uppercase();
                let secret = name.ends_with("TOKEN") || name.ends_with("KEY");
                (
                    k.as_os_str(),
                    if secret {
                        OsStr::new("[hidden]")
                    } else {
                        v.as_os_str()
                    },
                )
            })
            .collect();
        f.debug_struct("SpawnSpec")
            .field("program", &self.program)
            .field("args", &self.args)
            .field("cwd", &self.cwd)
            .field("env", &env)
            .field("env_remove", &self.env_remove)
            .field("path_env", &self.path_env)
            .field("stdin_piped", &self.stdin_piped)
            .field("noted", &self.noted)
            .field("models_home", &self.models_home)
            .finish()
    }
}

impl SpawnSpec {
    pub fn new(program: impl Into<OsString>) -> Self {
        SpawnSpec {
            program: program.into(),
            ..Default::default()
        }
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    pub fn cwd(mut self, dir: impl Into<PathBuf>) -> Self {
        self.cwd = Some(dir.into());
        self
    }

    pub fn env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// The child does not inherit `key` (a variable set with [`SpawnSpec::env`] still reaches it).
    pub fn env_remove(mut self, key: impl Into<OsString>) -> Self {
        self.env_remove.push(key.into());
        self
    }

    pub fn path_env(mut self, path: impl Into<OsString>) -> Self {
        self.path_env = Some(path.into());
        self
    }

    pub fn noted(mut self) -> Self {
        self.noted = true;
        self
    }

    pub fn uses_models(mut self, home: &Path) -> Self {
        self.models_home = Some(home.to_path_buf());
        self
    }

    pub fn stdin_piped(mut self) -> Self {
        self.stdin_piped = true;
        self
    }

    /// The program as given (for messages).
    pub fn program_name(&self) -> String {
        self.program.to_string_lossy().into_owned()
    }
}

/// Resolves `program` like a shell would, without one: a bare name is searched on `path_env` (default env `PATH`,
/// with PATHEXT on Windows so `claude` finds `claude.cmd`); a path is checked as given (relative to `cwd`). Blocking.
///
/// Only absolute PATH entries are searched. A relative entry (`.`, `node_modules\.bin`, an empty entry, which Unix
/// reads as `.`) would resolve against `cwd` — the project folder for a background agent — so a downloaded project
/// shipping a `claude.cmd` would run on Send to agent. Neither `cwd` nor the process's working directory is ever a
/// search root for a bare name.
pub fn resolve_program(
    program: &OsStr,
    path_env: Option<&OsStr>,
    cwd: Option<&Path>,
) -> io::Result<PathBuf> {
    let not_found = |why: String| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("{} not found ({why})", program.to_string_lossy()),
        )
    };
    let here = match cwd {
        Some(c) => c.to_path_buf(),
        None => std::env::current_dir()?,
    };
    let env_path = std::env::var_os("PATH");
    let paths = path_env.map(OsStr::to_os_string).or(env_path);
    let paths = match paths {
        Some(p) => {
            let kept: Vec<PathBuf> = std::env::split_paths(&p)
                .filter(|e| e.is_absolute())
                .collect();
            if kept.is_empty() && is_bare_name(program) {
                // `which` would read an empty list as one empty (= cwd) entry on Unix.
                return Err(not_found("no absolute PATH entries".into()));
            }
            Some(std::env::join_paths(kept).map_err(|e| not_found(e.to_string()))?)
        }
        None => None,
    };
    which::which_in(program, paths, &here).map_err(|e| not_found(e.to_string()))
}

/// `claude`, not `a/b`, `.\x` or `C:x`: a name looked up on PATH rather than a path.
fn is_bare_name(program: &OsStr) -> bool {
    let p = Path::new(program);
    p.components().count() == 1 && !p.has_root()
}

fn is_batch(p: &Path) -> bool {
    p.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
}

/// Set for every program OVS starts, and so for what those start: Windows then looks for a bare name (`git`) on PATH only,
/// not in the folder the program stands in first, which may be a project somebody else made. Other systems never look
/// there.
const NOT_FROM_HERE: (&str, &str) = ("NoDefaultCurrentDirectoryInExePath", "1");

/// A `tokio` command for `spec` with the program resolved, separate args, cwd, env, `kill_on_drop`, no window on
/// Windows, stdin closed and stdout/stderr piped. The building block of [`RealSpawner`]; callers that need other
/// stdio settings may change them before spawning. Blocking (program lookup).
pub fn command(spec: &SpawnSpec) -> io::Result<tokio::process::Command> {
    let exe = resolve_program(&spec.program, spec.path_env.as_deref(), spec.cwd.as_deref())?;
    let mut c = tokio::process::Command::new(&exe);
    c.args(&spec.args)
        .stdin(if spec.stdin_piped {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for k in &spec.env_remove {
        c.env_remove(k);
    }
    if cfg!(windows) {
        c.env(NOT_FROM_HERE.0, NOT_FROM_HERE.1);
    }
    c.envs(spec.env.iter().map(|(k, v)| (k, v)));
    if let Some(d) = &spec.cwd {
        c.current_dir(d);
    }
    #[cfg(windows)]
    c.creation_flags(CREATE_NO_WINDOW);
    Ok(c)
}

/// Starts `spec` detached: no stdio, its own process group, not killed with the caller (it outlives it). On
/// Windows an executable gets `DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP`; a `.cmd`/`.bat` gets a hidden console
/// (`CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP`) instead, since cmd.exe without any console would give the console
/// programs it starts a visible window. Returns the pid. Blocking.
pub fn spawn_detached(spec: &SpawnSpec) -> io::Result<u32> {
    let exe = resolve_program(&spec.program, spec.path_env.as_deref(), spec.cwd.as_deref())?;
    let mut c = std::process::Command::new(&exe);
    if cfg!(windows) {
        c.env(NOT_FROM_HERE.0, NOT_FROM_HERE.1);
    }
    c.args(&spec.args)
        .envs(spec.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(d) = &spec.cwd {
        c.current_dir(d);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let console = if is_batch(&exe) {
            CREATE_NO_WINDOW
        } else {
            DETACHED_PROCESS
        };
        c.creation_flags(console | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    #[cfg(not(windows))]
    let _ = is_batch(&exe);
    let mut child = c.spawn()?;
    let pid = child.id();
    // Reap it if it exits while we are still running (no zombie on Unix); dropping the handle never kills it.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(pid)
}

pub type BoxRead = Box<dyn AsyncRead + Send + Unpin>;
pub type BoxWrite = Box<dyn AsyncWrite + Send + Unpin>;
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A running child: wait for its exit code (`None` = killed by a signal / no code) or ask it to stop.
pub trait ChildProc: Send {
    fn wait(&mut self) -> BoxFuture<'_, io::Result<Option<i32>>>;
    fn start_kill(&mut self) -> io::Result<()>;
    /// Stops the child and everything it started. Default: [`ChildProc::start_kill`].
    fn kill_tree(&mut self) -> BoxFuture<'_, io::Result<()>> {
        let r = self.start_kill();
        Box::pin(async move { r })
    }
}

impl ChildProc for tokio::process::Child {
    fn wait(&mut self) -> BoxFuture<'_, io::Result<Option<i32>>> {
        Box::pin(async move { tokio::process::Child::wait(self).await.map(|s| s.code()) })
    }

    fn start_kill(&mut self) -> io::Result<()> {
        tokio::process::Child::start_kill(self)
    }

    /// On Windows, killing a `.cmd` shim's process kills only cmd.exe; the node process it started would keep running
    /// (and keep editing through `ovs mcp`). So the whole tree goes first with `taskkill /T /F`, then the child itself.
    fn kill_tree(&mut self) -> BoxFuture<'_, io::Result<()>> {
        Box::pin(async move {
            #[cfg(windows)]
            if let Some(pid) = self.id() {
                taskkill_tree(pid).await;
            }
            tokio::process::Child::start_kill(self)
        })
    }
}

/// `%SystemRoot%\System32\taskkill.exe /T /F /PID <pid>`: an absolute path (never a PATH lookup), no shell, no window,
/// at most a few seconds; failures are ignored (the caller still kills the child itself).
#[cfg(windows)]
async fn taskkill_tree(pid: u32) {
    let Some(root) = std::env::var_os("SystemRoot").filter(|r| !r.is_empty()) else {
        return;
    };
    let exe = PathBuf::from(root).join("System32").join("taskkill.exe");
    let mut c = tokio::process::Command::new(exe);
    c.args(["/T", "/F", "/PID", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .creation_flags(CREATE_NO_WINDOW);
    if let Ok(mut child) = c.spawn() {
        let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
    }
}

/// A started child with its pipes (`stdin` only when the spec asked for [`SpawnSpec::stdin_piped`]).
pub struct Spawned {
    pub stdin: Option<BoxWrite>,
    pub stdout: Option<BoxRead>,
    pub stderr: Option<BoxRead>,
    pub child: Box<dyn ChildProc>,
}

/// Starts processes. [`RealSpawner`] in production; tests pass fakes.
pub trait Spawner: Send + Sync {
    fn spawn(&self, spec: &SpawnSpec) -> io::Result<Spawned>;

    /// Whether `spec`'s program can be found, without starting it (`NotFound` when it cannot). Lets a caller refuse
    /// up front, before it changes anything. Blocking. Fakes that start nothing real may keep the default (found).
    fn locate(&self, _spec: &SpawnSpec) -> io::Result<()> {
        Ok(())
    }
}

/// [`command`] + spawn. Needs a tokio runtime; blocking (program lookup, process creation).
pub struct RealSpawner;

impl Spawner for RealSpawner {
    fn locate(&self, spec: &SpawnSpec) -> io::Result<()> {
        resolve_program(&spec.program, spec.path_env.as_deref(), spec.cwd.as_deref()).map(|_| ())
    }

    fn spawn(&self, spec: &SpawnSpec) -> io::Result<Spawned> {
        let mut c = command(spec)?;
        let mut child = c.spawn()?;
        if spec.noted {
            ovs_media::started::note(Path::new(c.as_std().get_program()), child.id());
        }
        let stdin = child.stdin.take().map(|s| Box::new(s) as BoxWrite);
        let stdout = child.stdout.take().map(|s| Box::new(s) as BoxRead);
        let stderr = child.stderr.take().map(|s| Box::new(s) as BoxRead);
        Ok(Spawned {
            stdin,
            stdout,
            stderr,
            child: Box::new(child),
        })
    }
}

pub fn real_spawner() -> Arc<dyn Spawner> {
    Arc::new(RealSpawner)
}

/// Spawns on the blocking pool (lookup and process creation are blocking calls).
pub async fn spawn_with(spawner: Arc<dyn Spawner>, spec: SpawnSpec) -> io::Result<Spawned> {
    tokio::task::spawn_blocking(move || {
        let Some(home) = spec.models_home.clone() else {
            return spawner.spawn(&spec);
        };
        let (held, at) = crate::models::folder::use_in(&home).map_err(io::Error::other)?;
        // A spec made before a move (an engine to start again later) goes to where they are now.
        let mut spec = spec;
        for (k, v) in &mut spec.env {
            if k == "HF_HOME" {
                *v = at.hf.clone().into_os_string();
            }
        }
        let mut sp = spawner.spawn(&spec)?;
        sp.child = Box::new(UsesModels {
            child: sp.child,
            _held: held,
        });
        Ok(sp)
    })
    .await
    .map_err(io::Error::other)?
}

/// A child that keeps the models where they are while it lives.
struct UsesModels {
    child: Box<dyn ChildProc>,
    _held: crate::models::folder::InUse,
}

impl ChildProc for UsesModels {
    fn wait(&mut self) -> BoxFuture<'_, io::Result<Option<i32>>> {
        self.child.wait()
    }
    fn start_kill(&mut self) -> io::Result<()> {
        self.child.start_kill()
    }
    fn kill_tree(&mut self) -> BoxFuture<'_, io::Result<()>> {
        self.child.kill_tree()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// The child exited by itself (its code, `None` without one).
    Exited(Option<i32>),
    /// `cancel` fired: the child was killed and has exited.
    Cancelled,
}

/// After the child exits, how long its pipes may stay open (held by a grandchild) before we stop reading.
const DRAIN_AFTER_EXIT: Duration = Duration::from_secs(2);

/// Reads `\n`-separated lines (a trailing `\r` removed, invalid UTF-8 replaced; a last line without `\n` included).
pub(crate) fn pump(r: BoxRead, kind: Stream, tx: mpsc::UnboundedSender<(Stream, String)>) {
    tokio::spawn(async move {
        let mut r = BufReader::new(r);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match r.read_until(b'\n', &mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if buf.last() == Some(&b'\n') {
                        buf.pop();
                    }
                    if buf.last() == Some(&b'\r') {
                        buf.pop();
                    }
                    if tx
                        .send((kind, String::from_utf8_lossy(&buf).into_owned()))
                        .is_err()
                    {
                        break;
                    }
                }
            }
        }
    });
}

/// Runs a started child to its end, handing each output line to `on_line` as it arrives. When `cancel` fires the
/// child is killed. Returns once the child has exited and its output is read.
pub async fn run_to_end(
    sp: Spawned,
    cancel: &CancellationToken,
    mut on_line: impl FnMut(Stream, String) + Send,
) -> io::Result<Ended> {
    let Spawned {
        stdout,
        stderr,
        mut child,
        ..
    } = sp;
    let (tx, mut rx) = mpsc::unbounded_channel();
    if let Some(s) = stdout {
        pump(s, Stream::Stdout, tx.clone());
    }
    if let Some(s) = stderr {
        pump(s, Stream::Stderr, tx.clone());
    }
    drop(tx);
    // Phase 1: until it exits or `cancel` fires.
    let exited = {
        let mut wait = child.wait();
        loop {
            tokio::select! {
                r = &mut wait => break Some(r?),
                Some((k, l)) = rx.recv() => on_line(k, l),
                () = cancel.cancelled() => break None,
            }
        }
    };
    let cancelled = exited.is_none();
    // Phase 2 (cancelled): kill it and wait for the exit.
    let code = match exited {
        Some(code) => code,
        None => {
            let _ = child.kill_tree().await;
            let mut wait = child.wait();
            loop {
                tokio::select! {
                    r = &mut wait => break r?,
                    Some((k, l)) = rx.recv() => on_line(k, l),
                }
            }
        }
    };
    let deadline = tokio::time::Instant::now() + DRAIN_AFTER_EXIT;
    while let Ok(Some((k, l))) = tokio::time::timeout_at(deadline, rx.recv()).await {
        on_line(k, l);
    }
    Ok(if cancelled {
        let _ = code;
        Ended::Cancelled
    } else {
        Ended::Exited(code)
    })
}

#[cfg(test)]
mod tests {
    use super::SpawnSpec;

    /// A program that lies in the folder a started program stands in is not what a bare name means.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_program_in_the_working_folder_is_not_found_by_its_bare_name() {
        let dir = std::env::temp_dir().join(format!("ovs here {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ovs-stand-in.bat"), "@echo from the project\r\n").unwrap();
        let cmd = std::path::Path::new(&std::env::var_os("SystemRoot").unwrap())
            .join(r"System32\cmd.exe");
        let say = |word: &str| {
            let spec = SpawnSpec::new(&cmd).args(["/d", "/c", word]).cwd(&dir);
            super::command(&spec).unwrap()
        };
        let bare = say("ovs-stand-in").output().await.unwrap();
        let by_path = say(r".\ovs-stand-in.bat").output().await.unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(!bare.status.success(), "{bare:?}");
        assert!(bare.stdout.is_empty(), "{bare:?}");
        assert!(by_path.status.success(), "{by_path:?}");
    }

    #[test]
    fn debug_hides_the_value_of_a_token() {
        let spec = SpawnSpec::new("python")
            .args(["-m", "ovs_engine", "fetch"])
            .env("HF_TOKEN", "hf_very_secret")
            .env("OTHER_SERVICE_TOKEN", "other_secret")
            .env("HF_HOME", "C:/ovs/models/hf")
            .env_remove("HF_ENDPOINT");
        let shown = format!("{spec:?}");
        assert!(!shown.contains("hf_very_secret"), "{shown}");
        assert!(!shown.contains("other_secret"), "{shown}");
        // The names stay, and everything else is shown as it is.
        assert!(
            shown.contains("HF_TOKEN") && shown.contains("OTHER_SERVICE_TOKEN"),
            "{shown}"
        );
        assert!(
            shown.contains("C:/ovs/models/hf") && shown.contains("ovs_engine"),
            "{shown}"
        );
        assert!(shown.contains("HF_ENDPOINT"), "{shown}");
    }
}
