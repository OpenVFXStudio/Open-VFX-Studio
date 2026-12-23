//! Work done aside: its own cache folder, and the lowest priority for what it starts.
use std::path::Path;

use ovs_media::{aside, cache_of};

#[tokio::test]
async fn work_aside_keeps_nothing_in_the_project() {
    let project = Path::new("C:/영상 하나");
    assert_eq!(cache_of(project), project.join("cache"));
    let own = std::env::temp_dir().join("ovs aside");
    let seen = aside(own.clone(), async {
        tokio::task::yield_now().await;
        cache_of(project)
    })
    .await;
    assert_eq!(seen, own);
    assert_eq!(cache_of(project), project.join("cache"));
}

/// Windows' own word for the priority of a program started aside.
#[cfg(windows)]
#[tokio::test]
async fn a_program_started_aside_has_the_lowest_priority() {
    let shell = Path::new(&std::env::var_os("SystemRoot").unwrap())
        .join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let args = [
        "-NoProfile",
        "-Command",
        "(Get-Process -Id $PID).PriorityClass",
    ]
    .map(Into::into);
    let run = ovs_media::run(&shell, &args, ovs_media::RunOpts::default());
    let said = aside(std::env::temp_dir(), run).await.unwrap().stdout;
    assert_eq!(said.trim(), "Idle");
}
