//! Unsafe code lives in this crate's `windows` module and nowhere else in OVS.
use std::path::{Path, PathBuf};

fn crates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// The lines of one `[section]` of a manifest.
fn section<'a>(toml: &'a str, name: &str) -> Vec<&'a str> {
    toml.lines()
        .map(str::trim)
        .skip_while(|l| *l != format!("[{name}]"))
        .skip(1)
        .take_while(|l| !l.starts_with('['))
        .collect()
}

#[test]
fn every_other_crate_takes_the_workspaces_ban_on_unsafe() {
    let root = std::fs::read_to_string(crates().join("../Cargo.toml")).unwrap();
    assert!(
        section(&root, "workspace.lints.rust").contains(&r#"unsafe_code = "forbid""#),
        "the workspace forbids unsafe code"
    );
    let mut seen = 0;
    for dir in std::fs::read_dir(crates()).unwrap() {
        let dir = dir.unwrap();
        let manifest = dir.path().join("Cargo.toml");
        if dir.file_name() == "ovs-signature" || !manifest.is_file() {
            continue;
        }
        let toml = std::fs::read_to_string(&manifest).unwrap();
        // `forbid` cannot be lifted inside a crate, so taking the workspace's lints is enough.
        assert!(
            section(&toml, "lints").contains(&"workspace = true"),
            "{} does not take the workspace's lints",
            manifest.display()
        );
        seen += 1;
    }
    assert!(seen >= 8, "only {seen} crates found");
}

#[test]
fn here_only_the_windows_module_allows_it() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for f in std::fs::read_dir(src).unwrap() {
        let f = f.unwrap();
        let text = std::fs::read_to_string(f.path()).unwrap();
        assert_eq!(
            text.contains("allow(unsafe_code)"),
            f.file_name() == "windows.rs",
            "{:?}",
            f.file_name()
        );
    }
}
