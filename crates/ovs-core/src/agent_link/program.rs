//! Finds the Claude Code, Codex or Antigravity a person has installed, and makes sure it is the maker's own program before
//! OVS starts it. OVS downloads none of them.
//!
//! An installation of its own comes first (PATH, then where the makers' installers put it), then the copy inside the
//! maker's desktop app, which works with the sign-in it finds for itself. The search runs at every start, so a program
//! that was updated, moved or removed meanwhile is seen as it is now.
//!
//! A program of the person's own that is not the maker's stops the search with a refusal: quietly taking another would
//! hide that something on this computer calls itself `claude`. A copy in a desktop app may be half downloaded, so there
//! the search goes on.
use std::any::Any;
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use ovs_signature::Refusal;
use serde::Serialize;

/// Who makes a program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Maker {
    Claude,
    Codex,
    /// Google.
    Antigravity,
}

impl Maker {
    pub fn label(self) -> &'static str {
        match self {
            Maker::Claude => "Claude Code",
            Maker::Codex => "Codex",
            Maker::Antigravity => "Antigravity",
        }
    }

    /// The command's name.
    pub fn command(self) -> &'static str {
        match self {
            Maker::Claude => "claude",
            Maker::Codex => "codex",
            Maker::Antigravity => "agy",
        }
    }

    /// Whom the certificate the maker signs with was issued to, exactly: on a Mac the name and team Apple gave, read from
    /// the makers' own apps, elsewhere the organisation.
    pub fn publisher(self) -> &'static str {
        match (self, cfg!(target_os = "macos")) {
            (Maker::Claude, false) => "Anthropic, PBC",
            (Maker::Claude, true) => "Anthropic PBC (Q6L2SF6YDW)",
            (Maker::Codex, false) => "OpenAI OpCo, LLC",
            (Maker::Codex, true) => "OpenAI OpCo, LLC (2DC432GLL2)",
            (Maker::Antigravity, false) => "Google LLC",
            (Maker::Antigravity, true) => "Google LLC (EQHXZ8M8AV)",
        }
    }

    /// The oldest version OVS talks to: for Claude Code the first that waits for the tool servers before the first turn,
    /// for Codex and Antigravity the one this link was tried with.
    pub fn oldest(self) -> [u64; 3] {
        match self {
            Maker::Claude => [2, 1, 221],
            Maker::Codex => [0, 179, 0],
            Maker::Antigravity => [1, 6, 4],
        }
    }

    /// The maker's page on its desktop app: OVS uses the program inside, so nobody needs a terminal to get one. Antigravity's
    /// has none inside: there it is the page on the program itself.
    pub fn app_url(self) -> &'static str {
        match self {
            Maker::Claude => "https://code.claude.com/docs/en/desktop-quickstart",
            Maker::Codex if cfg!(windows) => "https://learn.chatgpt.com/docs/windows/windows-app",
            Maker::Codex => "https://learn.chatgpt.com/docs/app",
            Maker::Antigravity => self.install_url(),
        }
    }

    /// The maker's own page on installing it.
    pub fn install_url(self) -> &'static str {
        match self {
            Maker::Claude => "https://code.claude.com/docs/en/setup",
            Maker::Codex => "https://developers.openai.com/codex/cli",
            Maker::Antigravity => "https://antigravity.google/docs/getting-started/?tab=cli",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    /// An installation of its own.
    Installed,
    /// The copy inside the maker's desktop app.
    DesktopApp,
}

/// Keeps a checked file from being changed or replaced while it lives.
pub type Held = Box<dyn Any + Send + Sync>;

/// A program that may be started. Keep the value until it has started, then drop it: while it is held, the maker's
/// updater cannot replace the file.
pub struct Program {
    pub path: PathBuf,
    pub version: String,
    pub source: Source,
    pub held: Option<Held>,
}

impl std::fmt::Debug for Program {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Program")
            .field("path", &self.path)
            .field("version", &self.version)
            .field("source", &self.source)
            .finish()
    }
}

/// Why a found program is not started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    /// No signature, or one that does not hold: the file was changed.
    Unsigned,
    /// Signed by somebody else.
    WrongMaker,
    /// Who made it cannot be checked: the file cannot be read, or this system has no check.
    CannotCheck,
    /// A script stands where the program should be.
    NotAProgram,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    Missing,
    Refused { reason: Reason, path: PathBuf },
    TooOld { version: String },
}

impl Problem {
    /// The maker's page that helps: the app for who has no program yet, else the one on installing and updating it.
    pub fn page(&self, maker: Maker) -> &'static str {
        match self {
            Problem::Missing => maker.app_url(),
            Problem::Refused { .. } | Problem::TooOld { .. } => maker.install_url(),
        }
    }

    /// What the person is told.
    pub fn sentence(&self, maker: Maker) -> String {
        let (name, page) = (maker.label(), self.page(maker));
        match self {
            Problem::Missing => format!(
                "{name} is not installed on this computer. Install it from {page}, then send your message again."
            ),
            Problem::Refused {
                reason: Reason::CannotCheck,
                ..
            } if cfg!(not(any(windows, target_os = "macos"))) => format!(
                "Open VFX Studio can't check yet who made a program on this system, so it does not start {name}."
            ),
            Problem::Refused { reason, path } => {
                let why = match reason {
                    Reason::Unsigned => "has no valid signature",
                    Reason::WrongMaker => "is not signed by its maker",
                    Reason::CannotCheck => "could not be checked",
                    Reason::NotAProgram => "is a script, not the program itself",
                };
                format!(
                    "The {name} at {} {why}, so Open VFX Studio did not start it. Install it again from {page}.",
                    path.display()
                )
            }
            Problem::TooOld { version } => {
                let [a, b, c] = maker.oldest();
                format!(
                    "{name} {version} is too old: Open VFX Studio needs {a}.{b}.{c} or newer. Update it, then send your message again."
                )
            }
        }
    }
}

/// Finds a maker's program. [`Installed`] in production; tests pass their own.
pub trait Programs: Send + Sync {
    /// Blocking: it reads the whole program to check it.
    fn find(&self, maker: Maker) -> Result<Program, Problem>;
}

/// What this computer has.
pub struct Installed;

impl Programs for Installed {
    fn find(&self, maker: Maker) -> Result<Program, Problem> {
        let places = Places::here(maker);
        choose(maker, &candidates(maker, &places), &verify, &version_of)
    }
}

/// The maker's program in an installation of its own, checked, and held as every [`Program`] is. Blocking.
pub fn own_installation(maker: Maker, home: &Path) -> Option<Program> {
    let places = Places {
        home: Some(home.to_path_buf()),
        ..Places::here(maker)
    };
    let mut own = candidates(maker, &places);
    own.retain(|c| c.source == Source::Installed);
    choose(maker, &own, &verify, &version_of).ok()
}

/// Where to look.
#[derive(Debug, Clone, Default)]
pub struct Places {
    pub path: Option<OsString>,
    pub home: Option<PathBuf>,
    /// Where apps keep their data: `%APPDATA%`, on a Mac `~/Library/Application Support`.
    pub roaming: Option<PathBuf>,
    /// `%LOCALAPPDATA%`.
    pub local: Option<PathBuf>,
    /// The folders of the maker's Store app, newest first.
    pub store: Vec<PathBuf>,
    /// Folders for programs that may be missing in the PATH this process got.
    pub usual: Vec<PathBuf>,
    /// The folders apps are in (a Mac), the computer's before the person's.
    pub apps: Vec<PathBuf>,
}

impl Places {
    pub fn here(maker: Maker) -> Places {
        let dir = |k: &str| {
            std::env::var_os(k)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        let mac = cfg!(target_os = "macos");
        let home = std::env::home_dir();
        let of_home = |rel: &str| home.as_ref().filter(|_| mac).map(|h| h.join(rel));
        Places {
            path: std::env::var_os("PATH"),
            roaming: of_home("Library/Application Support").or_else(|| dir("APPDATA")),
            local: dir("LOCALAPPDATA"),
            store: match maker {
                Maker::Codex => store_folders("OpenAI.Codex_"),
                Maker::Claude | Maker::Antigravity => Vec::new(),
            },
            // Homebrew's folder on an Apple chip, and the one of Intel Macs and other installers: an app that is opened
            // from the Dock gets a PATH without them.
            usual: ["/opt/homebrew/bin", "/usr/local/bin"]
                .iter()
                .filter(|_| mac)
                .map(PathBuf::from)
                .collect(),
            apps: std::iter::once(PathBuf::from("/Applications"))
                .filter(|_| mac)
                .chain(of_home("Applications"))
                .collect(),
            home,
        }
    }
}

/// A place where the program may be. `program` is `None` for a script with no program behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub found: PathBuf,
    pub program: Option<PathBuf>,
    pub source: Source,
}

/// Every place that has something, in the order they are tried.
pub fn candidates(maker: Maker, p: &Places) -> Vec<Candidate> {
    let name = maker.command();
    let exe = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let mut files: Vec<(PathBuf, Source)> = Vec::new();
    let mut own = |f: PathBuf| files.push((f, Source::Installed));
    for d in p.path.iter().flat_map(std::env::split_paths) {
        // A relative entry would be looked up in the project's folder. The entries of `WindowsApps` are links that only
        // Windows' own launcher follows.
        if !d.is_absolute() || d.ends_with("Microsoft\\WindowsApps") {
            continue;
        }
        own(d.join(&exe));
        if cfg!(windows) {
            own(d.join(format!("{name}.cmd")));
        }
    }
    for d in &p.usual {
        own(d.join(&exe));
    }
    if let Some(h) = &p.home {
        own(h.join(".local").join("bin").join(&exe));
    }
    if let Some(r) = &p.roaming {
        own(r.join("npm").join(format!("{name}.cmd")));
    }
    if let Some(l) = &p.local {
        own(l.join("Microsoft").join("WinGet").join("Links").join(&exe));
    }
    match maker {
        Maker::Claude => files.extend(claude_desktop(p, &exe)),
        Maker::Antigravity => {
            if let Some(l) = &p.local {
                files.push((l.join("agy").join("bin").join(&exe), Source::Installed));
            }
        }
        Maker::Codex => {
            for s in &p.store {
                files.push((
                    s.join("app").join("resources").join(&exe),
                    Source::DesktopApp,
                ));
            }
            for a in &p.apps {
                let cli = a.join("ChatGPT.app/Contents/Resources/codex-cli");
                files.push((cli.join(CODEX_APP), Source::DesktopApp));
            }
        }
    }
    let mut seen = Vec::new();
    files
        .into_iter()
        .filter(|(f, _)| f.is_file())
        .map(|(found, source)| {
            let shim = found
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("cmd"));
            Candidate {
                program: if shim {
                    behind_shim(maker, &found)
                } else if is_script(&found) {
                    behind_script(maker, &found)
                } else {
                    Some(found.clone())
                },
                found,
                source,
            }
        })
        .filter(|c| {
            let key = c.program.clone().unwrap_or_else(|| c.found.clone());
            let new = !seen.contains(&key);
            seen.push(key);
            new
        })
        .collect()
}

/// The copies the Claude desktop app keeps for its Code tab, newest first: `claude-code\<version>\claude.exe`, in newer
/// apps one folder deeper; on a Mac the program is inside an app of its own there.
fn claude_desktop(p: &Places, exe: &str) -> Vec<(PathBuf, Source)> {
    let mut roots = Vec::new();
    if let Some(l) = &p.local {
        roots.extend(folders(&l.join("Claude-Data")));
        roots.extend(
            folders(&l.join("Packages"))
                .into_iter()
                .filter(|d| starts_with(d, "Claude_"))
                .map(|d| d.join("LocalCache").join("Roaming").join("Claude")),
        );
    }
    roots.extend(p.roaming.iter().map(|r| r.join("Claude")));
    let mut found = Vec::new();
    for r in roots {
        for v in folders(&r.join("claude-code")) {
            let Some(n) = v.file_name().and_then(|n| numbers(&n.to_string_lossy())) else {
                continue;
            };
            for d in std::iter::once(v.clone()).chain(folders(&v)) {
                found.push((n, d.join(exe)));
                found.push((n, d.join("claude.app/Contents/MacOS").join(exe)));
            }
        }
    }
    found.sort_by_key(|a| std::cmp::Reverse(a.0));
    found
        .into_iter()
        .map(|(_, f)| (f, Source::DesktopApp))
        .collect()
}

fn folders(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    v.sort();
    v
}

fn starts_with(dir: &Path, prefix: &str) -> bool {
    dir.file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with(prefix))
}

/// The folders of the Store app whose package name starts with `prefix`, newest first, from the list Windows keeps for
/// this user (the folder that holds them cannot be listed).
fn store_folders(prefix: &str) -> Vec<PathBuf> {
    const LIST: &str = "HKCU\\Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\Repository\\Packages";
    let Some(root) = std::env::var_os("SystemRoot").filter(|_| cfg!(windows)) else {
        return Vec::new();
    };
    let reg = Path::new(&root).join("System32").join("reg.exe");
    let query = |args: &[&str]| {
        output_of(Command::new(&reg).arg("query").args(args), QUICK)
            .map(|(_, out)| out)
            .unwrap_or_default()
    };
    let mut found: Vec<([u64; 3], PathBuf)> = Vec::new();
    for key in query(&[LIST, "/f", prefix, "/k"]).lines() {
        let Some(name) = key.trim().rsplit('\\').next() else {
            continue;
        };
        let Some(version) = name.strip_prefix(prefix).and_then(numbers) else {
            continue;
        };
        let key = format!("{LIST}\\{name}");
        for line in query(&[key.as_str(), "/v", "PackageRootFolder"]).lines() {
            if let Some((_, dir)) = line.split_once("REG_SZ") {
                found.push((version, PathBuf::from(dir.trim())));
            }
        }
    }
    found.sort_by_key(|a| std::cmp::Reverse(a.0));
    found.into_iter().map(|(_, d)| d).collect()
}

/// The program an npm shim (`claude.cmd`) starts. The shim itself is never run: only the program behind it is signed.
fn behind_shim(maker: Maker, shim: &Path) -> Option<PathBuf> {
    let mut text = String::new();
    std::fs::File::open(shim)
        .ok()?
        .take(64 * 1024)
        .read_to_string(&mut text)
        .ok()?;
    let dir = shim.parent()?;
    let exe = format!("{}.exe", maker.command());
    for quoted in text.split('"').skip(1).step_by(2) {
        let Some(rest) = ["%dp0%", "%~dp0"]
            .iter()
            .find_map(|p| quoted.strip_prefix(p))
        else {
            continue;
        };
        let target = dir.join(rest.trim_start_matches('\\'));
        if target
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(&exe))
        {
            return target.is_file().then_some(target);
        }
        // Codex's shim starts a script, which starts the program that came in a package of its own.
        if maker == Maker::Codex && target.ends_with("@openai\\codex\\bin\\codex.js") {
            let package = target.parent()?.parent()?;
            return codex_in(package).into_iter().find(|p| p.is_file());
        }
    }
    None
}

/// The program in OpenAI's own package for a Mac, beside its `bin` folder.
const CODEX_APP: &str = "CodexCLI.app/Contents/MacOS/codex";

/// Whether a command is a text that another program runs (`#!`), as macOS and Linux have them.
fn is_script(file: &Path) -> bool {
    let mut start = [0; 2];
    std::fs::File::open(file).is_ok_and(|mut f| f.read_exact(&mut start).is_ok()) && start == *b"#!"
}

/// The program that a maker's script starts, by where the script really lies (the command is a link to it). Its text is not
/// followed. The script itself is never run: only the program behind it is signed.
fn behind_script(maker: Maker, script: &Path) -> Option<PathBuf> {
    let real = std::fs::canonicalize(script).ok()?;
    if maker != Maker::Codex {
        return None;
    }
    let package = real.parent()?.parent()?;
    let mut places = vec![package.join(CODEX_APP)];
    if real.ends_with("@openai/codex/bin/codex.js") {
        places.extend(codex_in(package));
    }
    places.into_iter().find(|p| p.is_file())
}

/// Where the npm package of Codex keeps the program for this computer.
fn codex_in(package: &Path) -> Vec<PathBuf> {
    let (own, target) = match (cfg!(target_os = "macos"), cfg!(target_arch = "aarch64")) {
        (false, true) => ("codex-win32-arm64", "aarch64-pc-windows-msvc"),
        (false, false) => ("codex-win32-x64", "x86_64-pc-windows-msvc"),
        (true, true) => ("codex-darwin-arm64", "aarch64-apple-darwin"),
        (true, false) => ("codex-darwin-x64", "x86_64-apple-darwin"),
    };
    let exe = format!("codex{}", std::env::consts::EXE_SUFFIX);
    let inside = |p: PathBuf| p.join("vendor").join(target).join("bin").join(&exe);
    let mut v = vec![inside(
        package.join("node_modules").join("@openai").join(own),
    )];
    v.extend(package.parent().map(|scope| inside(scope.join(own))));
    v.push(inside(package.to_path_buf()));
    v
}

/// A program whose signature holds.
pub struct Verified {
    pub path: PathBuf,
    pub publisher: String,
    pub held: Held,
}

fn verify(path: &Path) -> Result<Verified, Refusal> {
    let c = ovs_signature::check(path)?;
    Ok(Verified {
        path: c.path.clone(),
        publisher: c.publisher.clone(),
        held: Box::new(c),
    })
}

/// The first candidate that is the maker's own and new enough, or what is wrong with the ones there are.
pub fn choose(
    maker: Maker,
    candidates: &[Candidate],
    verify: &dyn Fn(&Path) -> Result<Verified, Refusal>,
    version: &dyn Fn(&Path) -> Option<String>,
) -> Result<Program, Problem> {
    let mut problem = None;
    for c in candidates {
        let refused = |reason| Problem::Refused {
            reason,
            path: c.found.clone(),
        };
        let Some(program) = &c.program else {
            problem.get_or_insert(refused(Reason::NotAProgram));
            continue;
        };
        let checked = verify(program)
            .map_err(|r| match r {
                Refusal::Unsigned | Refusal::NotValid(_) | Refusal::Moved => Reason::Unsigned,
                Refusal::Nameless => Reason::WrongMaker,
                Refusal::Unreadable(_) | Refusal::Unsupported => Reason::CannotCheck,
            })
            .and_then(|v| {
                (v.publisher == maker.publisher())
                    .then_some(v)
                    .ok_or(Reason::WrongMaker)
            });
        let v = match checked {
            Ok(v) => v,
            Err(reason) if c.source == Source::Installed => return Err(refused(reason)),
            Err(reason) => {
                problem.get_or_insert(refused(reason));
                continue;
            }
        };
        let path = plain(&v.path);
        // The version is asked of the checked program, still held.
        let Some(version) = version(&path) else {
            problem.get_or_insert(refused(Reason::CannotCheck));
            continue;
        };
        if numbers(&version).is_none_or(|n| n < maker.oldest()) {
            problem.get_or_insert(Problem::TooOld { version });
            continue;
        }
        return Ok(Program {
            path,
            version,
            source: c.source,
            held: Some(v.held),
        });
    }
    Err(problem.unwrap_or(Problem::Missing))
}

/// The path without the `\\?\` that resolving it adds: some programs cannot work with their own path in that form.
fn plain(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => p.to_path_buf(),
    }
}

/// The first three numbers of a version (`2.1.353 (Claude Code)`, `26.1215.9514.0_x64__…`).
pub fn numbers(s: &str) -> Option<[u64; 3]> {
    let mut parts = s.trim().split('.');
    let mut n = [0; 3];
    for (i, slot) in n.iter_mut().enumerate() {
        let Some(p) = parts.next() else {
            return (i > 1).then_some(n);
        };
        let digits: String = p.chars().take_while(char::is_ascii_digit).collect();
        *slot = digits.parse().ok()?;
    }
    Some(n)
}

const QUICK: Duration = Duration::from_secs(10);
/// A first start can be slow: Windows' virus scan reads the whole program.
const VERSION_WAIT: Duration = Duration::from_secs(40);

/// What `--version` says, as numbers and dots: `2.1.353 (Claude Code)`, `codex-cli 0.179.0`.
fn version_of(program: &Path) -> Option<String> {
    let (ok, out) = output_of(Command::new(program).arg("--version"), VERSION_WAIT)?;
    ok.then_some(())?;
    parse_version(&out)
}

pub fn parse_version(out: &str) -> Option<String> {
    out.split_whitespace()
        .find(|w| w.starts_with(|c: char| c.is_ascii_digit()) && numbers(w).is_some())
        .map(|w| crate::agent_link::one_line(w, 40))
}

/// Runs a command to its end without a window: whether it succeeded and what it printed (at most 64 KB). `None`: it did
/// not start, or not finish in time.
fn output_of(c: &mut Command, wait: Duration) -> Option<(bool, String)> {
    c.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        // Never a project's folder.
        .current_dir(std::env::temp_dir());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(ovs_media::platform::CREATE_NO_WINDOW);
    }
    let mut child = c.spawn().ok()?;
    let out = child.stdout.take()?;
    let read = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = out.take(64 * 1024).read_to_end(&mut b);
        String::from_utf8_lossy(&b).into_owned()
    });
    let end = Instant::now() + wait;
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return Some((s.success(), read.join().ok()?)),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// A web page in the person's browser. The caller has checked the address.
pub fn open_page(url: &str) -> crate::process::SpawnSpec {
    if cfg!(windows) {
        let root =
            std::env::var_os("SystemRoot").unwrap_or_else(|| OsStr::new("C:\\Windows").into());
        let exe = Path::new(&root).join("System32").join("rundll32.exe");
        return crate::process::SpawnSpec::new(exe).args(["url.dll,FileProtocolHandler", url]);
    }
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    crate::process::SpawnSpec::new(opener).args([url])
}
