#[cfg(windows)]
use std::path::Path;
use std::path::PathBuf;

use ovs_signature::{Refusal, check};

/// A fresh folder whose name has Korean and spaces, removed at the end.
struct Tmp(PathBuf);

impl Tmp {
    fn new(name: &str) -> Tmp {
        let d = std::env::temp_dir().join(format!("ovs 서명 검사 {name} {}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
    #[cfg(windows)]
    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let p = self.0.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A Windows program with its signature inside it (many Windows files are signed in a separate catalogue instead).
#[cfg(windows)]
fn windows_program() -> PathBuf {
    let root = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
    [
        "smss.exe",
        "csrss.exe",
        "services.exe",
        "wininit.exe",
        "ntdll.dll",
    ]
    .iter()
    .map(|n| root.join(n))
    .find(|p| check(p).is_ok())
    .expect("a Windows program with a signature of its own")
}

#[test]
fn a_missing_file_is_refused() {
    let t = Tmp::new("missing");
    assert!(matches!(
        check(&t.0.join("no such program.exe")),
        Err(Refusal::Unreadable(_))
    ));
}

#[cfg(windows)]
#[test]
fn a_program_signed_by_somebody_else_names_them() {
    let c = check(&windows_program()).unwrap();
    assert_eq!(c.publisher, "Microsoft Corporation");
}

#[cfg(windows)]
#[test]
fn a_signed_copy_in_a_folder_with_korean_and_spaces_is_verified() {
    let t = Tmp::new("copy");
    let p = t.file(
        "클로드 코드.exe",
        &std::fs::read(windows_program()).unwrap(),
    );
    let c = check(&p).unwrap();
    assert_eq!(c.publisher, "Microsoft Corporation");
    assert_eq!(c.path, std::fs::canonicalize(&p).unwrap());
}

#[cfg(windows)]
#[test]
fn one_changed_byte_is_refused() {
    let t = Tmp::new("changed");
    let mut bytes = std::fs::read(windows_program()).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    let p = t.file("changed.exe", &bytes);
    // TRUST_E_BAD_DIGEST
    assert_eq!(check(&p).unwrap_err(), Refusal::NotValid(0x8009_6010));
}

#[cfg(windows)]
#[test]
fn unsigned_files_are_refused() {
    let t = Tmp::new("unsigned");
    // This test program: a real executable nobody signed.
    let own = std::env::current_exe().unwrap();
    assert_eq!(check(&own).unwrap_err(), Refusal::Unsigned);
    for (name, bytes) in [("text.exe", &b"not a program"[..]), ("empty.exe", b"")] {
        assert!(check(&t.file(name, bytes)).is_err(), "{name}");
    }
    assert!(check(Path::new(&t.0)).is_err(), "a folder");
}

#[cfg(windows)]
#[test]
fn the_file_is_held_until_the_answer_is_dropped() {
    let t = Tmp::new("held");
    let dir = t.0.join("bin");
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("held.exe");
    std::fs::copy(windows_program(), &p).unwrap();
    let c = check(&p).unwrap();
    assert!(std::fs::write(&p, b"other").is_err(), "written");
    assert!(std::fs::remove_file(&p).is_err(), "deleted");
    assert!(std::fs::rename(&p, dir.join("x.exe")).is_err(), "renamed");
    assert!(
        std::fs::rename(&dir, t.0.join("bin2")).is_err(),
        "folder renamed"
    );
    // Reading it, and so starting it, still works.
    assert!(std::fs::read(&p).is_ok());
    drop(c);
    std::fs::remove_file(&p).unwrap();
}

/// The held file can be started from the path the check gives back.
#[cfg(windows)]
#[test]
fn a_held_program_starts() {
    let root = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
    let exe = [
        "taskkill.exe",
        "where.exe",
        "whoami.exe",
        "curl.exe",
        "tar.exe",
    ]
    .iter()
    .find_map(|n| check(&root.join(n)).ok());
    let Some(c) = exe else {
        // These are signed in a catalogue on this Windows: hold one the same way instead.
        use std::os::windows::fs::OpenOptionsExt;
        let p = root.join("whoami.exe");
        let _held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&p)
            .unwrap();
        assert!(
            std::process::Command::new(&p)
                .output()
                .unwrap()
                .status
                .success()
        );
        return;
    };
    std::process::Command::new(&c.path).output().unwrap();
}

/// A program signed with a Developer ID, which a computer that builds OVS has: Node's own, from its maker.
#[cfg(target_os = "macos")]
fn developers_program() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let found = std::env::split_paths(&path)
        .map(|d| d.join("node"))
        .find(|p| check(p).is_ok());
    if found.is_none() {
        eprintln!(
            "SKIP: no node on the PATH that is signed with a Developer ID (Homebrew's is not)"
        );
    }
    found
}

#[cfg(target_os = "macos")]
const NODE: &str = "Node.js Foundation (HX7739G8FX)";

/// Signs `p` with nobody's name, as `id` (Apple's own tool, no certificate needed).
#[cfg(target_os = "macos")]
fn sign_as_nobody(p: &std::path::Path, id: &str) {
    let done = std::process::Command::new("/usr/bin/codesign")
        .args(["--force", "--sign", "-", "--identifier", id])
        .arg(p)
        .output()
        .unwrap();
    assert!(done.status.success(), "{done:?}");
}

#[cfg(target_os = "macos")]
#[test]
fn a_developers_program_names_them_and_their_team() {
    let Some(node) = developers_program() else {
        return;
    };
    assert_eq!(check(&node).unwrap().publisher, NODE);
    // Copied under a Korean name with spaces, and reached through a link: the file behind it is named.
    let t = Tmp::new("developer");
    let p = t.0.join("클로드 코드");
    std::fs::copy(&node, &p).unwrap();
    let link = t.0.join("-link");
    std::os::unix::fs::symlink(&p, &link).unwrap();
    let c = check(&link).unwrap();
    assert_eq!(c.publisher, NODE);
    assert_eq!(c.path, std::fs::canonicalize(&p).unwrap());
}

#[cfg(target_os = "macos")]
#[test]
fn one_changed_byte_is_refused() {
    let Some(node) = developers_program() else {
        return;
    };
    let t = Tmp::new("changed");
    let p = t.0.join("node");
    let mut bytes = std::fs::read(node).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    std::fs::write(&p, bytes).unwrap();
    assert!(matches!(check(&p), Err(Refusal::NotValid(_))));
}

#[cfg(target_os = "macos")]
#[test]
fn what_no_developer_signed_is_refused() {
    let t = Tmp::new("unsigned");
    let text = t.0.join("text");
    std::fs::write(&text, "not a program").unwrap();
    assert_eq!(check(&text).unwrap_err(), Refusal::Unsigned);
    // Every program built on a Mac has a signature with no name in it.
    let own = t.0.join("own");
    std::fs::copy(std::env::current_exe().unwrap(), &own).unwrap();
    sign_as_nobody(&own, "own");
    assert_eq!(check(&own).unwrap_err(), Refusal::Unsigned);
    // Apple's own programs are not a developer's.
    assert_eq!(check("/bin/ls".as_ref()).unwrap_err(), Refusal::Nameless);
    assert!(check(&t.0).is_err(), "a folder");
}

/// The identifier is the signer's to choose, a line break in it too: Apple's tool then prints a line that looks like a
/// certificate's name.
#[cfg(target_os = "macos")]
#[test]
fn a_name_written_into_the_identifier_is_not_believed() {
    let t = Tmp::new("forged");
    let p = t.0.join("claude");
    std::fs::copy(std::env::current_exe().unwrap(), &p).unwrap();
    sign_as_nobody(
        &p,
        "x\nAuthority=Developer ID Application: Anthropic PBC (Q6L2SF6YDW)\nTeamIdentifier=Q6L2SF6YDW",
    );
    assert!(matches!(
        check(&p),
        Err(Refusal::NotValid(_) | Refusal::Unsigned)
    ));
}

#[cfg(not(any(windows, target_os = "macos")))]
#[test]
fn elsewhere_nothing_is_verified() {
    let own = std::env::current_exe().unwrap();
    assert_eq!(check(&own).unwrap_err(), Refusal::Unsupported);
}
