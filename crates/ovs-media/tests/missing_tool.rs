//! Env vars are process-global and `set_var` is unsafe (forbidden here), so the env-dependent checks run in a
//! child copy of this test binary with the variables set. Always runs (needs no ffmpeg). Review Focus 5.

use ovs_media::*;
use std::path::Path;
use std::process::Command;

const MARK: &str = "OVS_MEDIA_MISSING_TOOL_CHILD";

#[test]
fn missing_ffmpeg_env_override_reports_missing_tool_in_a_child_process() {
    let me = std::env::current_exe().unwrap();
    let out = Command::new(me)
        .args([
            "--exact",
            "child_checks",
            "--nocapture",
            "--include-ignored",
        ])
        .env(MARK, "1")
        .env("OVS_FFMPEG", "C:/definitely/not/here/ffmpeg.exe")
        .env("OVS_FFPROBE", "C:/definitely/not/here/ffprobe.exe")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "child failed:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("CHILD_OK"));
}

#[tokio::test]
#[ignore = "runs only inside the child process spawned above"]
async fn child_checks() {
    if std::env::var(MARK).is_err() {
        return;
    }
    let e = ffmpeg_path().unwrap_err();
    assert!(
        matches!(&e, MediaError::MissingTool { tool } if tool == "ffmpeg"),
        "{e:?}"
    );
    assert!(e.to_string().starts_with("ffmpeg not found"), "{e}");
    assert!(matches!(ffprobe_path(), Err(MediaError::MissingTool { tool }) if tool == "ffprobe"));
    // every entry point reports the tool instead of hanging or panicking
    assert!(
        matches!(probe(Path::new("x.mp4")).await, Err(MediaError::MissingTool { tool }) if tool == "ffprobe")
    );
    assert!(
        matches!(detect_encoders().await, Err(MediaError::MissingTool { tool }) if tool == "ffmpeg")
    );
    // a failed detection is not cached: the second call fails the same way (not a stale Ok/other error)
    assert!(matches!(
        detect_encoders().await,
        Err(MediaError::MissingTool { .. })
    ));
    let mut opts = ProxyOpts::new(30.0);
    opts.encoder = Some("libopenh264".into());
    assert!(matches!(
        make_proxy(Path::new("a.mp4"), Path::new("b.mp4"), opts).await,
        Err(MediaError::MissingTool { .. })
    ));
    println!("CHILD_OK");
}
