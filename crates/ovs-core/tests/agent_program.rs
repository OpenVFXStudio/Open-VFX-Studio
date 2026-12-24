//! Finding the person's Claude Code and Codex, and starting only the maker's own: the order of the places, the program
//! behind an npm shim, and every reason for a refusal. The programs are empty files in a folder with a space and Korean;
//! who signed them is what each test says. The signature check itself is tested in `ovs-signature`.
use crate::common;

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use common::Tmp;
use ovs_core::agent_link::program::{
    Candidate, Maker, Places, Problem, Program, Reason, Source, Verified, candidates, choose,
    numbers, parse_version,
};
use ovs_signature::Refusal;

const EXE: &str = std::env::consts::EXE_SUFFIX;

struct Pc {
    _tmp: Tmp,
    root: PathBuf,
}

impl Pc {
    fn new() -> Pc {
        let tmp = Tmp::new("ovs-programs-");
        let root = tmp.path().join("내 컴퓨터 1");
        std::fs::create_dir_all(&root).unwrap();
        Pc { _tmp: tmp, root }
    }

    fn file(&self, rel: &str, text: &str) -> PathBuf {
        let p = self.root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        p
    }

    fn exe(&self, rel: &str) -> PathBuf {
        self.file(&format!("{rel}{EXE}"), "")
    }

    fn places(&self) -> Places {
        let path = [self.root.join("bin"), self.root.join("bin 2")];
        Places {
            path: Some(std::env::join_paths(path).unwrap()),
            home: Some(self.root.join("home")),
            roaming: Some(self.root.join("roaming")),
            local: Some(self.root.join("local")),
            store: vec![self.root.join("store new"), self.root.join("store old")],
            usual: vec![self.root.join("homebrew/bin")],
            apps: vec![
                self.root.join("Applications"),
                self.root.join("home/Applications"),
            ],
        }
    }
}

fn programs(maker: Maker, p: &Places) -> Vec<PathBuf> {
    candidates(maker, p)
        .into_iter()
        .filter_map(|c| c.program)
        .collect()
}

fn signed(path: &Path, by: &str) -> Result<Verified, Refusal> {
    Ok(Verified {
        path: path.to_path_buf(),
        publisher: by.to_string(),
        held: Box::new(()),
    })
}

fn at(path: &str, source: Source) -> Candidate {
    Candidate {
        found: path.into(),
        program: Some(path.into()),
        source,
    }
}

fn pick(
    maker: Maker,
    c: &[Candidate],
    check: &dyn Fn(&Path) -> Result<Verified, Refusal>,
) -> Result<Program, Problem> {
    choose(maker, c, check, &|_| Some("99.0.0".into()))
}

#[test]
fn an_installation_of_its_own_comes_before_the_desktop_app() {
    let pc = Pc::new();
    let app = pc.exe("local/Claude-Data/claude_x/claude-code/9.9.9/abc/claude");
    let native = pc.exe("home/.local/bin/claude");
    let second = pc.exe("bin 2/claude");
    let first = pc.exe("bin/claude");
    assert_eq!(
        programs(Maker::Claude, &pc.places()),
        vec![first, second, native, app.clone()]
    );
    let all = candidates(Maker::Claude, &pc.places());
    let of_app: Vec<_> = all
        .iter()
        .filter(|c| c.source == Source::DesktopApp)
        .collect();
    assert_eq!(of_app.len(), 1);
    assert_eq!(of_app[0].program.as_ref(), Some(&app));
}

#[test]
fn the_newest_copy_in_the_desktop_app_comes_first_by_number_not_by_letter() {
    let pc = Pc::new();
    let old = pc.exe("local/Claude-Data/claude_x/claude-code/2.1.99/a/claude");
    let new = pc.exe("local/Claude-Data/claude_x/claude-code/2.1.353/b/claude");
    // An older app keeps it one folder higher, in another place; a folder that is no version is not looked in.
    let older = pc.exe("roaming/Claude/claude-code/2.0.7/claude");
    pc.exe("local/Claude-Data/claude_x/claude-code/tmp/claude");
    assert_eq!(programs(Maker::Claude, &pc.places()), vec![new, old, older]);
}

/// Where Google's installer puts it on Windows; on a Mac it is `~/.local/bin`, looked in for all. The desktop app has no
/// such program.
#[test]
fn antigravity_is_found_where_its_installer_puts_it() {
    let pc = Pc::new();
    let own = pc.exe("local/agy/bin/agy");
    let home = pc.exe("home/.local/bin/agy");
    pc.exe("local/Programs/antigravity/resources/bin/language_server");
    assert_eq!(programs(Maker::Antigravity, &pc.places()), vec![home, own]);
}

#[test]
fn codex_is_found_in_the_store_app() {
    let pc = Pc::new();
    let old = pc.exe("store old/app/resources/codex");
    let new = pc.exe("store new/app/resources/codex");
    assert_eq!(programs(Maker::Codex, &pc.places()), vec![new, old]);
}

/// As the Claude desktop app keeps it on a Mac: the program is an app of its own, inside a folder of the version.
#[test]
fn claude_is_found_inside_its_app_in_the_desktop_apps_folder() {
    let pc = Pc::new();
    let inside = "claude.app/Contents/MacOS/claude";
    let old = pc.exe(&format!("roaming/Claude/claude-code/2.1.99/{inside}"));
    let new = pc.exe(&format!("roaming/Claude/claude-code/2.1.355/ade3/{inside}"));
    assert_eq!(programs(Maker::Claude, &pc.places()), vec![new, old]);
}

/// A Mac gives an app that is opened from the Dock a PATH without the folders package managers put programs in.
#[test]
fn the_folders_an_app_does_not_get_in_its_path_are_looked_in_after_it() {
    let pc = Pc::new();
    let usual = pc.exe("homebrew/bin/claude");
    let on_path = pc.exe("bin/claude");
    assert_eq!(programs(Maker::Claude, &pc.places()), vec![on_path, usual]);
    let c = candidates(Maker::Claude, &pc.places());
    assert!(c.iter().all(|c| c.source == Source::Installed));
}

/// As the ChatGPT app has it on a Mac: the name has no ending there, whatever this test runs on.
#[test]
fn codex_is_found_inside_the_chatgpt_app() {
    let pc = Pc::new();
    let inside = "ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex";
    let own = pc.file(&format!("home/Applications/{inside}"), "");
    let all = pc.file(&format!("Applications/{inside}"), "");
    assert_eq!(programs(Maker::Codex, &pc.places()), vec![all, own]);
    let c = candidates(Maker::Codex, &pc.places());
    assert!(c.iter().all(|c| c.source == Source::DesktopApp));
    assert!(programs(Maker::Claude, &pc.places()).is_empty());
}

/// What npm and the makers' own packages put on the PATH is a link to a script, or a script: the program behind it is
/// taken, a script never.
#[cfg(target_os = "macos")]
#[test]
fn the_program_behind_a_script_is_taken_not_the_script() {
    let pc = Pc::new();
    let js = pc.file(
        "lib/node_modules/@openai/codex/bin/codex.js",
        "#!/usr/bin/env node\n",
    );
    std::fs::create_dir_all(pc.root.join("bin")).unwrap();
    std::os::unix::fs::symlink(&js, pc.root.join("bin/codex")).unwrap();
    assert_eq!(
        candidates(Maker::Codex, &pc.places())[0].program,
        None,
        "a script with nothing behind it"
    );
    let (own, target) = if cfg!(target_arch = "aarch64") {
        ("codex-darwin-arm64", "aarch64-apple-darwin")
    } else {
        ("codex-darwin-x64", "x86_64-apple-darwin")
    };
    let real = |p: &Path| std::fs::canonicalize(p).unwrap();
    let npm = pc.exe(&format!(
        "lib/node_modules/@openai/{own}/vendor/{target}/bin/codex"
    ));
    assert_eq!(programs(Maker::Codex, &pc.places()), vec![real(&npm)]);

    // The layout of the ChatGPT app, linked from elsewhere.
    let sh = pc.file("codex-cli/bin/codex", "#!/bin/sh\n");
    let app = pc.exe("codex-cli/CodexCLI.app/Contents/MacOS/codex");
    std::fs::remove_file(pc.root.join("bin/codex")).unwrap();
    std::os::unix::fs::symlink(&sh, pc.root.join("bin/codex")).unwrap();
    assert_eq!(programs(Maker::Codex, &pc.places()), vec![real(&app)]);

    pc.file("bin/claude", "#!/bin/sh\necho pretend\n");
    assert_eq!(candidates(Maker::Claude, &pc.places())[0].program, None);
}

#[test]
fn a_relative_path_entry_is_never_searched() {
    let pc = Pc::new();
    let mut p = pc.places();
    p.path = Some(std::env::join_paths([".", "node_modules/.bin"]).unwrap());
    assert!(candidates(Maker::Claude, &p).is_empty());
}

#[cfg(windows)]
#[test]
fn the_program_behind_an_npm_shim_is_taken_not_the_shim() {
    let pc = Pc::new();
    let line = |target: &str| format!("@ECHO off\r\nSETLOCAL\r\n\"%dp0%\\{target}\"   %*\r\n");
    pc.file(
        "roaming/npm/claude.cmd",
        &line("node_modules\\@anthropic-ai\\claude-code\\bin\\claude.exe"),
    );
    let claude = pc.exe("roaming/npm/node_modules/@anthropic-ai/claude-code/bin/claude");
    assert_eq!(programs(Maker::Claude, &pc.places()), vec![claude]);

    pc.file(
        "roaming/npm/codex.cmd",
        "\"%_prog%\"  \"%dp0%\\node_modules\\@openai\\codex\\bin\\codex.js\" %*",
    );
    let (own, target) = if cfg!(target_arch = "aarch64") {
        ("codex-win32-arm64", "aarch64-pc-windows-msvc")
    } else {
        ("codex-win32-x64", "x86_64-pc-windows-msvc")
    };
    // Beside the package, where npm puts it when it can; its own folder comes first.
    let beside = pc.exe(&format!(
        "roaming/npm/node_modules/@openai/{own}/vendor/{target}/bin/codex"
    ));
    assert_eq!(programs(Maker::Codex, &pc.places()), vec![beside]);
    let inside = pc.exe(&format!(
        "roaming/npm/node_modules/@openai/codex/node_modules/@openai/{own}/vendor/{target}/bin/codex"
    ));
    assert_eq!(programs(Maker::Codex, &pc.places()), vec![inside]);
}

#[cfg(windows)]
#[test]
fn a_shim_with_no_program_behind_it_is_named_as_that_unless_there_is_another() {
    let pc = Pc::new();
    let shim = pc.file(
        "bin/claude.cmd",
        "@echo pretend\r\n\"C:\\evil\\claude.exe\"",
    );
    let c = candidates(Maker::Claude, &pc.places());
    assert_eq!(c[0].program, None);
    let never = |_: &Path| -> Result<Verified, Refusal> { panic!("a script is never checked") };
    assert_eq!(
        pick(Maker::Claude, &c, &never).unwrap_err(),
        Problem::Refused {
            reason: Reason::NotAProgram,
            path: shim
        }
    );
    pc.exe("home/.local/bin/claude");
    let c = candidates(Maker::Claude, &pc.places());
    assert!(pick(Maker::Claude, &c, &|p| signed(p, Maker::Claude.publisher())).is_ok());
}

#[test]
fn nothing_there_is_missing() {
    let c = candidates(Maker::Claude, &Pc::new().places());
    let r = pick(Maker::Claude, &c, &|p| signed(p, Maker::Claude.publisher()));
    assert_eq!(r.unwrap_err(), Problem::Missing);
}

#[test]
fn only_the_makers_exact_name_is_accepted() {
    let c = [at("C:/a/claude.exe", Source::Installed)];
    let ok = pick(Maker::Claude, &c, &|p| signed(p, Maker::Claude.publisher())).unwrap();
    assert_eq!((ok.path, ok.version), (c[0].found.clone(), "99.0.0".into()));
    assert!(ok.held.is_some(), "held until it has started");
    for other in [
        "Anthropic, PBC Ltd",
        "Anthropic PBC",
        "Anthropic PBC (Q6L2SF6YDX)",
        "Anthropic PBC (2DC432GLL2)",
        "Not Anthropic, PBC",
        "anthropic, pbc",
        "Anthropic",
        "OpenAI OpCo, LLC",
        "Microsoft Corporation",
        "",
    ] {
        assert_eq!(
            pick(Maker::Claude, &c, &|p| signed(p, other)).unwrap_err(),
            Problem::Refused {
                reason: Reason::WrongMaker,
                path: c[0].found.clone()
            },
            "{other}"
        );
    }
    assert!(
        pick(Maker::Codex, &c, &|p| signed(p, Maker::Codex.publisher())).is_ok(),
        "each maker has its own name"
    );
}

/// A `claude` of the person's own that is not Anthropic's is said, not passed over for the next one.
#[test]
fn a_refused_installation_is_not_passed_over_in_silence() {
    let c = [
        at("C:/a/claude.exe", Source::Installed),
        at("C:/app/claude.exe", Source::DesktopApp),
    ];
    for (refusal, reason) in [
        (Refusal::Unsigned, Reason::Unsigned),
        (Refusal::NotValid(0x8009_6010), Reason::Unsigned),
        (Refusal::Moved, Reason::Unsigned),
        (Refusal::Nameless, Reason::WrongMaker),
        (Refusal::Unsupported, Reason::CannotCheck),
        (Refusal::Unreadable("locked".into()), Reason::CannotCheck),
    ] {
        let check = |p: &Path| match p == c[0].found {
            true => Err(refusal.clone()),
            false => signed(p, Maker::Claude.publisher()),
        };
        assert_eq!(
            pick(Maker::Claude, &c, &check).unwrap_err(),
            Problem::Refused {
                reason,
                path: c[0].found.clone()
            }
        );
    }
}

/// The desktop app may be in the middle of its own update: a copy that does not check out yet is passed over.
#[test]
fn a_half_written_copy_in_the_desktop_app_is_passed_over() {
    let c = [
        at("C:/app/3/claude.exe", Source::DesktopApp),
        at("C:/app/2/claude.exe", Source::DesktopApp),
    ];
    let check = |p: &Path| match p == c[0].found {
        true => Err(Refusal::NotValid(1)),
        false => signed(p, Maker::Claude.publisher()),
    };
    let got = pick(Maker::Claude, &c, &check).unwrap();
    assert_eq!(
        (got.path, got.source),
        (c[1].found.clone(), Source::DesktopApp)
    );
}

#[test]
fn too_old_is_said_only_when_there_is_no_newer_one() {
    let c = [
        at("C:/old/claude.exe", Source::Installed),
        at("C:/app/claude.exe", Source::DesktopApp),
    ];
    let check = |p: &Path| signed(p, Maker::Claude.publisher());
    let version = |p: &Path| {
        Some(
            if p == c[0].found {
                "2.1.220"
            } else {
                "2.1.221"
            }
            .to_string(),
        )
    };
    let got = choose(Maker::Claude, &c, &check, &version).unwrap();
    assert_eq!(got.version, "2.1.221");
    let e = choose(Maker::Claude, &c[..1], &check, &version).unwrap_err();
    assert_eq!(
        e,
        Problem::TooOld {
            version: "2.1.220".into()
        }
    );
    let said = e.sentence(Maker::Claude);
    assert!(
        said.contains("2.1.220") && said.contains("2.1.221"),
        "{said}"
    );
}

/// Nothing is run before it is checked: asking for the version starts the program.
#[test]
fn a_program_is_not_asked_for_its_version_before_it_is_checked() {
    let c = [at("C:/a/claude.exe", Source::Installed)];
    let ran = RefCell::new(0);
    let version = |_: &Path| {
        *ran.borrow_mut() += 1;
        Some("9.0.0".to_string())
    };
    for by in ["Somebody else", ""] {
        let _ = choose(Maker::Claude, &c, &|p| signed(p, by), &version);
    }
    let _ = choose(Maker::Claude, &c, &|_| Err(Refusal::Unsigned), &version);
    assert_eq!(*ran.borrow(), 0);
    let _ = choose(
        Maker::Claude,
        &c,
        &|p| signed(p, Maker::Claude.publisher()),
        &version,
    );
    assert_eq!(*ran.borrow(), 1);
}

#[test]
fn versions_are_read_from_what_the_programs_print() {
    let v = |s: &str| parse_version(s);
    assert_eq!(v("2.1.353 (Claude Code)\n").as_deref(), Some("2.1.353"));
    assert_eq!(v("codex-cli 0.179.0\r\n").as_deref(), Some("0.179.0"));
    assert_eq!(
        v("codex-cli 0.180.0-alpha.3").as_deref(),
        Some("0.180.0-alpha.3")
    );
    assert_eq!(v("hello"), None);
    assert_eq!(v(""), None);
    assert_eq!(numbers("0.180.0-alpha.3"), Some([0, 180, 0]));
    assert_eq!(numbers("26.1215.9514.0_x64__2p2"), Some([26, 1215, 9514]));
    assert!(numbers("2.1.99") < numbers("2.1.353"));
    assert_eq!(numbers("99999999999999999999999.1.1"), None);
}

/// Who has no program yet is sent to the maker's app, which needs no terminal; who has one to mend, to the page about it.
#[test]
fn who_has_no_program_is_sent_to_the_app() {
    // Antigravity's app holds no program to use: the page on installing that is the only one.
    let page = Maker::Antigravity.install_url();
    assert_eq!(Problem::Missing.page(Maker::Antigravity), page);
    for maker in [Maker::Claude, Maker::Codex] {
        assert_ne!(maker.app_url(), maker.install_url());
        assert_eq!(Problem::Missing.page(maker), maker.app_url());
        let old = Problem::TooOld {
            version: "0.1.0".into(),
        };
        assert_eq!(old.page(maker), maker.install_url());
        let refused = Problem::Refused {
            reason: Reason::Unsigned,
            path: "C:/x/claude.exe".into(),
        };
        assert_eq!(refused.page(maker), maker.install_url());
    }
}

#[test]
fn every_problem_says_what_to_do() {
    for maker in [Maker::Claude, Maker::Codex, Maker::Antigravity] {
        let missing = Problem::Missing.sentence(maker);
        assert!(missing.contains(maker.app_url()), "{missing}");
        assert!(missing.contains(maker.label()), "{missing}");
        let refused = Problem::Refused {
            reason: Reason::WrongMaker,
            path: "C:/x/claude.exe".into(),
        }
        .sentence(maker);
        assert!(refused.contains("C:/x/claude.exe"), "{refused}");
        assert!(refused.contains(maker.install_url()), "{refused}");
    }
}

/// What is on this computer, looked at by hand: `cargo test … what_this_computer_has -- --ignored --nocapture`. It starts what
/// it finds with `--version` and nothing else.
#[test]
#[ignore = "needs the makers' programs"]
fn what_this_computer_has() {
    use ovs_core::agent_link::program::{Installed, Programs};
    for maker in [Maker::Claude, Maker::Codex, Maker::Antigravity] {
        for c in candidates(maker, &Places::here(maker)) {
            let program = c.program.as_deref();
            let by = program.map(|p| ovs_signature::check(p).map(|c| c.publisher.clone()));
            println!("{maker:?} {:?} {}: {by:?}", c.source, c.found.display());
        }
        println!("{maker:?} -> {:?}", Installed.find(maker));
    }
}
