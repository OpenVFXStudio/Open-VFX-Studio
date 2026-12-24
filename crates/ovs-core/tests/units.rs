//! Pure pieces: resource lookup (P6/P21), the auth helpers, range parsing, path helpers, P8 error mapping, session
//! and settings files.
use crate::common;

use std::path::{Path, PathBuf};

use common::Tmp;
use ovs_core::auth::{Policy, canonical_path, cookie_value, policy, same_token};
use ovs_core::import::{asset_path, is_inside_rel, relative, resolve};
use ovs_core::routes::media::{RangeSpec, parse_range};
use ovs_core::session::{Session, read_session, remove_session, write_session};
use ovs_core::settings::{AgentChoice, Settings, load_settings, save_settings};
use ovs_core::{ApiError, resolve_resource};
use serde_json::json;

fn lookup(env: Option<&str>, exe: Option<&str>, existing: &[&str], repo: Option<&str>) -> PathBuf {
    let existing: Vec<PathBuf> = existing.iter().map(PathBuf::from).collect();
    resolve_resource(
        env.map(Into::into),
        exe.map(Path::new),
        "scene-runtime.js",
        "packages/scene/dist/scene-runtime.js",
        |p| existing.iter().any(|e| e == p),
        |_| repo.map(PathBuf::from),
    )
}

#[test]
fn a_disk_that_does_not_answer_is_given_up_after_the_limit() {
    use ovs_core::service::answered_within;
    use std::io::{Error, ErrorKind};
    use std::time::{Duration, Instant};
    let long = Duration::from_secs(60);
    assert_eq!(answered_within(long, || Ok(7)).unwrap(), 7);
    let said = answered_within::<()>(long, || Err(Error::from(ErrorKind::PermissionDenied)));
    assert_eq!(said.unwrap_err().kind(), ErrorKind::PermissionDenied);

    // It is never answered while this waits.
    let (keep, never) = std::sync::mpsc::channel::<()>();
    let at = Instant::now();
    let said = answered_within(Duration::from_millis(50), move || {
        let _ = never.recv();
        Ok(())
    });
    assert_eq!(said.unwrap_err().kind(), ErrorKind::TimedOut);
    assert!(at.elapsed() < Duration::from_secs(20));
    drop(keep);
}

#[test]
fn resource_lookup_env_wins_even_when_missing() {
    assert_eq!(
        lookup(
            Some("/x/rt.js"),
            Some("/app"),
            &["/app/scene-runtime.js"],
            None
        ),
        PathBuf::from("/x/rt.js")
    );
    // empty env is ignored
    assert_eq!(
        lookup(Some(""), Some("/app"), &["/app/scene-runtime.js"], None),
        Path::new("/app").join("scene-runtime.js")
    );
}

#[test]
fn resource_lookup_shipped_next_to_the_exe_then_repo_dev_path_then_shipped_path_for_errors() {
    let ship = Path::new("/app").join("scene-runtime.js");
    let dev = Path::new("/repo").join("packages/scene/dist/scene-runtime.js");
    assert_eq!(
        lookup(None, Some("/app"), &[ship.to_str().unwrap()], Some("/repo")),
        ship
    );
    assert_eq!(
        lookup(None, Some("/app"), &[dev.to_str().unwrap()], Some("/repo")),
        dev
    );
    // repo found but no dev build, or no repo marker: the shipped path (so the MissingTool message names it)
    assert_eq!(lookup(None, Some("/app"), &[], Some("/repo")), ship);
    assert_eq!(
        lookup(None, Some("/app"), &[dev.to_str().unwrap()], None),
        ship
    );
}

#[test]
fn the_real_lookups_find_this_repo_from_the_test_exe() {
    // The test exe lives under <repo>/target, so the walk-up from the exe dir reaches pnpm-workspace.yaml.
    if std::env::var_os("OVS_SCENE_RUNTIME").is_none() {
        let rt = ovs_core::resolve_scene_runtime();
        assert!(
            rt.ends_with("packages/scene/dist/scene-runtime.js"),
            "{}",
            rt.display()
        );
        assert!(rt.is_file());
    }
    if std::env::var_os("OVS_STUDIO_DIST").is_none() {
        let d = ovs_core::resolve_studio_dist();
        assert!(
            d.ends_with("apps/studio/dist") || d.ends_with("studio"),
            "{}",
            d.display()
        );
    }
}

#[test]
fn canonical_path_decodes_each_segment_once_and_keeps_encoded_slashes_in_their_segment() {
    assert_eq!(canonical_path("/%61pi/health"), "/api/health");
    assert_eq!(canonical_path("/%6Dedia/a.txt"), "/media/a.txt");
    assert_eq!(
        canonical_path("/media/..%2Fsecret.txt"),
        "/media/..%2Fsecret.txt"
    );
    assert_eq!(canonical_path("/media/%2e%2e/x"), "/media/../x");
    assert_eq!(
        canonical_path("/media/%EC%8D%B8%20a.txt"),
        "/media/%EC%8D%B8%20a.txt"
    );
    // decoded once here (to `%25`), then re-encoded; the Path extractor decodes the parameter once more to `%25`
    assert_eq!(canonical_path("/media/%2525"), "/media/%2525");
    assert_eq!(canonical_path("/"), "/");
}

#[test]
fn policy_is_keyed_on_the_matched_route_and_denies_by_default() {
    assert_eq!(policy(None), Policy::Deny);
    assert_eq!(policy(Some("/")), Policy::Public);
    assert_eq!(policy(Some("/assets/{*path}")), Policy::Public);
    assert_eq!(policy(Some("/media/{*rest}")), Policy::Media);
    assert_eq!(policy(Some("/media/asset/{id}")), Policy::Media);
    assert_eq!(policy(Some("/api/events")), Policy::Events);
    assert_eq!(policy(Some("/api/health")), Policy::Api);
    // a route added later (Task 13) gets its prefix's policy
    assert_eq!(policy(Some("/api/comments/{id}/resolve")), Policy::Api);
    assert_eq!(policy(Some("/other")), Policy::Deny);
}

#[test]
fn same_token_compares_exactly() {
    assert!(same_token(Some("abc"), "abc"));
    assert!(!same_token(Some("abd"), "abc"));
    assert!(!same_token(Some("ab"), "abc"));
    assert!(!same_token(None, "abc"));
    assert_eq!(
        cookie_value(Some("a=1; ovs_media=x=y; b=2"), "ovs_media").as_deref(),
        Some("x=y")
    );
    assert_eq!(cookie_value(None, "ovs_media"), None);
}

#[test]
fn parses_ranges_like_routes_ts() {
    assert_eq!(parse_range(None, 10), RangeSpec::Whole);
    assert_eq!(
        parse_range(Some("bytes=2-5"), 10),
        RangeSpec::Part { start: 2, end: 5 }
    );
    assert_eq!(
        parse_range(Some("bytes=-3"), 10),
        RangeSpec::Part { start: 7, end: 9 }
    );
    assert_eq!(
        parse_range(Some("bytes=4-"), 10),
        RangeSpec::Part { start: 4, end: 9 }
    );
    assert_eq!(
        parse_range(Some("bytes=4-100"), 10),
        RangeSpec::Part { start: 4, end: 9 }
    );
    assert_eq!(parse_range(Some("bytes=50-60"), 10), RangeSpec::Bad);
    assert_eq!(parse_range(Some("bytes=-0"), 10), RangeSpec::Bad);
    assert_eq!(parse_range(Some("bytes=5-2"), 10), RangeSpec::Bad);
    assert_eq!(parse_range(Some("bytes=0-1,4-5"), 10), RangeSpec::Whole);
    assert_eq!(parse_range(Some("junk"), 10), RangeSpec::Whole);
    assert_eq!(parse_range(Some("bytes=-"), 10), RangeSpec::Whole);
}

#[test]
fn path_helpers_match_node_for_korean_and_dot_dot_names() {
    let base = std::env::temp_dir().join("내 영상 프로젝트");
    assert_eq!(resolve(&base, "a/../b.txt"), base.join("b.txt"));
    assert_eq!(
        relative(&base, &base.join("media").join("바 clip.mp4")),
        Path::new("media").join("바 clip.mp4").to_string_lossy()
    );
    assert!(is_inside_rel("..notes.txt"));
    assert!(!is_inside_rel(".."));
    assert!(!is_inside_rel("../x"));
    assert!(!is_inside_rel(&relative(
        &base,
        &base.parent().unwrap().join("x")
    )));
    assert_eq!(
        asset_path(&base, &base.join("media").join("바 clip.mp4")),
        "media/바 clip.mp4"
    );
    let outside = base.parent().unwrap().join("x.mp4");
    assert_eq!(asset_path(&base, &outside), outside.to_string_lossy());
    #[cfg(windows)]
    {
        // case-insensitive on Windows, and another drive comes back absolute
        let upper = PathBuf::from(base.to_string_lossy().to_uppercase());
        assert_eq!(relative(&base, &upper.join("a.txt")), "a.txt");
        assert_eq!(relative(Path::new("C:\\p"), Path::new("D:\\x")), "D:\\x");
    }
}

#[test]
fn p8_missing_tools_map_to_missing_tool_errors_naming_the_tool() {
    let e: ApiError = ovs_media::MediaError::MissingTool {
        tool: "ffmpeg".into(),
    }
    .into();
    assert_eq!(e.code, "MissingTool");
    assert!(e.message.starts_with("ffmpeg not found"), "{}", e.message);
    assert_eq!(e.body()["error"]["code"], "MissingTool");
    let r: ApiError = ovs_render::RenderError::MissingTool {
        tool: "chrome".into(),
        hint: " (set OVS_CHROME)".into(),
    }
    .into();
    assert_eq!(r.code, "MissingTool");
    assert!(r.message.starts_with("chrome not found"));
    // A job that fails on a missing tool names it in its error.
    let j = ovs_core::JobError::failed(ovs_media::MediaError::MissingTool {
        tool: "ffprobe".into(),
    });
    assert!(matches!(j, ovs_core::JobError::Failed(m) if m.starts_with("ffprobe not found")));
}

#[test]
fn error_body_has_code_message_and_optional_item() {
    let e = ApiError::invalid("x");
    assert_eq!(
        e.body(),
        json!({ "error": { "code": "Invalid", "message": "x" } })
    );
    let e = ApiError::from_op(ovs_project::OpError::new("Locked", "m", Some("i1")));
    assert_eq!(e.status.as_u16(), 409);
    assert_eq!(
        e.body(),
        json!({ "error": { "code": "Locked", "message": "m", "item": "i1" } })
    );
}

/// session.json is replaced atomically (temp file in the same folder, then rename): an existing file is never
/// rewritten in place (a hard link planted as session.json keeps its other name's content), no temp file is left, and
/// on Unix the file is private (0600).
#[test]
fn session_file_is_replaced_atomically_and_leaves_no_temp_file() {
    let home = Tmp::new("ovs-session-atomic-");
    let other = home.path().join("other.txt");
    std::fs::write(&other, "keep me").unwrap();
    std::fs::hard_link(&other, home.path().join("session.json")).unwrap();
    for (i, token) in ["first", "second"].into_iter().enumerate() {
        let s = Session {
            port: 40000 + i as u16,
            token: token.into(),
            pid: 9,
            version: None,
        };
        write_session(home.path(), &s).unwrap();
        assert_eq!(read_session(home.path()), Some(s));
    }
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "keep me");
    let mut names: Vec<String> = std::fs::read_dir(home.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, vec!["other.txt", "session.json"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(home.path().join("session.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    remove_session(home.path(), "second").unwrap();
    assert!(!home.path().join("session.json").exists());
}

#[test]
fn session_file_is_written_and_removed_only_when_still_ours() {
    let home = Tmp::new("ovs-session-");
    let s = Session {
        port: 47811,
        token: "t1".into(),
        pid: 7,
        version: None,
    };
    write_session(home.path(), &s).unwrap();
    let text = std::fs::read_to_string(home.path().join("session.json")).unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&text).unwrap(),
        json!({ "port": 47811, "token": "t1", "pid": 7 })
    );
    assert_eq!(read_session(home.path()), Some(s));
    remove_session(home.path(), "other").unwrap();
    assert!(home.path().join("session.json").exists());
    remove_session(home.path(), "t1").unwrap();
    assert!(!home.path().join("session.json").exists());
    assert_eq!(ovs_core::DEFAULT_PORT, 47811);
}

#[test]
fn settings_fall_back_to_defaults_field_by_field() {
    let home = Tmp::new("ovs-settings-");
    assert_eq!(load_settings(home.path()), Settings::default());
    std::fs::write(
        home.path().join("settings.json"),
        r#"{"agent":"robot","customCommand":"my-agent --x"}"#,
    )
    .unwrap();
    let s = load_settings(home.path());
    assert_eq!(s.agent, AgentChoice::Claude);
    assert_eq!(s.custom_command.as_deref(), Some("my-agent --x"));
    save_settings(
        home.path(),
        &Settings {
            agent: AgentChoice::Codex,
            custom_command: None,
            ..Settings::default()
        },
    )
    .unwrap();
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(home.path().join("settings.json")).unwrap())
            .unwrap();
    assert_eq!(
        v,
        json!({ "agent": "codex", "talk": "here", "customCommand": null, "autoApproveOvsTools": true, "claudeAuth": "plan", "claudeModel": null, "codexModel": null, "claudeEffort": null, "codexEffort": null, "antigravityModel": null, "antigravityEffort": null, "developerMode": false,
                "modelQuality": "balanced", "engineIdleMinutes": 15, "engineRamShare": 0.5, "recordWithoutAsking": false, "installWithoutAsking": false, "showAdultAddons": false })
    );
}

#[test]
fn ovs_render_finds_dev_tools_only_in_the_workspace_holding_the_executable() {
    // The test exe is under <repo>/target: the workspace is found from the exe dir (P35: never from the cwd).
    let root = ovs_render::scene::dev_workspace_root().expect("workspace above the test exe");
    assert!(root.join("pnpm-workspace.yaml").is_file());
    let exe = std::env::current_exe().unwrap();
    assert!(
        exe.starts_with(&root),
        "{} not under {}",
        exe.display(),
        root.display()
    );
}
