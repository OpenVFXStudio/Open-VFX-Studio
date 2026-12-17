//! When an effect host stops answering (stage 3 Task 7): an effect page that never yields (a loop that does not end)
//! runs on the host's own thread (the sandboxed pages share the host's renderer process), so the host's own timers
//! never fire and it cannot say which page it is.
//!
//! The worker turns the debugger on when it opens the host (it cannot be turned on while the thread is held; its
//! breakpoints stay off, so a page's `debugger;` statement does not stop it) and notes which scripts belong to which
//! page. Held, the thread still takes `Debugger.pause` and `Runtime.terminateExecution` (not `Runtime.evaluate` or
//! `Debugger.enable`): [`unfreeze`] pauses it, reads which page's script is on the stack, stops that script and lets the
//! thread go.
use crate::scene::sandbox::scene_path_of;
use chromiumoxide::Page;
use chromiumoxide::cdp::js_protocol::debugger::{EventPaused, PauseParams, ResumeParams};
use chromiumoxide::cdp::js_protocol::runtime::{EvaluateParams, TerminateExecutionParams};
use futures::StreamExt;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long the host may take to answer a plain evaluation before it counts as held.
const ALIVE_WAIT: Duration = Duration::from_secs(1);
/// How often a worker waiting for an answer checks that the host still runs.
const POLL: Duration = Duration::from_secs(1);
/// How long each debugger command that finds and stops the holding script may take.
const COMMAND_WAIT: Duration = Duration::from_secs(3);
/// How long a just-started script's `scriptParsed` may take to reach the listener that notes it.
const PARSED_WAIT: Duration = Duration::from_millis(500);

/// Where a page of the chain is served: its decoded path under the scene origin, and a folder effect's folder
/// (`/effects/glow/`), whose scripts are the page's too.
#[derive(Clone)]
pub(super) struct Served {
    pub page: String,
    pub folder: Option<String>,
}

/// The chain index of the page a script URL belongs to (`None`: the host's, OVS's, made at run time, elsewhere).
pub(super) fn page_of(served: &[Served], url: &str) -> Option<usize> {
    let path = scene_path_of(url)?;
    served
        .iter()
        .position(|s| s.page == path || s.folder.as_deref().is_some_and(|f| path.starts_with(f)))
}

/// The scripts of the chain's pages, by script id: only those (code a page makes at run time, every frame perhaps,
/// is not kept).
pub(super) type Scripts = Arc<Mutex<HashMap<String, usize>>>;

/// Whether the page's main thread answers a plain evaluation soon.
pub(super) async fn alive(page: &Page) -> bool {
    let Ok(params) = EvaluateParams::builder()
        .expression("1")
        .return_by_value(true)
        .build()
    else {
        return false;
    };
    matches!(
        tokio::time::timeout(ALIVE_WAIT, page.execute(params)).await,
        Ok(Ok(_))
    )
}

/// Settles once the host has not answered for `limit` in a row (checked every second); never without a page.
pub(super) async fn held_for(page: Option<Page>, limit: Duration) {
    let Some(page) = page else {
        return std::future::pending().await;
    };
    let mut since: Option<Instant> = None;
    loop {
        tokio::time::sleep(POLL).await;
        let asked = Instant::now();
        if alive(&page).await {
            since = None;
        } else if since.get_or_insert(asked).elapsed() >= limit {
            return;
        }
    }
}

/// The host's thread is held: which page holds it (the debugger pauses the thread and reads the scripts on its
/// stack), then that script is stopped and the thread let go. The page's chain index when found.
pub(super) async fn unfreeze(page: &Page, scripts: &Scripts) -> Option<usize> {
    let found = held_by(page, scripts).await;
    let _ = tokio::time::timeout(
        COMMAND_WAIT,
        page.execute(TerminateExecutionParams::default()),
    )
    .await;
    let _ = tokio::time::timeout(COMMAND_WAIT, page.execute(ResumeParams::default())).await;
    found
}

async fn held_by(page: &Page, scripts: &Scripts) -> Option<usize> {
    let mut paused = page.event_listener::<EventPaused>().await.ok()?;
    tokio::time::timeout(COMMAND_WAIT, page.execute(PauseParams::default()))
        .await
        .ok()?
        .ok()?;
    let stop = tokio::time::timeout(COMMAND_WAIT, paused.next())
        .await
        .ok()??;
    // The script that holds the thread may have just started: its `scriptParsed` can still be on its way.
    let until = Instant::now() + PARSED_WAIT;
    loop {
        let found = {
            let known = scripts.lock().ok()?;
            stop.call_frames
                .iter()
                .find_map(|f| known.get(f.location.script_id.inner()).copied())
        };
        if found.is_some() || Instant::now() >= until {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_belong_to_their_page_or_folder() {
        let served = [
            Served {
                page: "/effects/a.html".into(),
                folder: None,
            },
            Served {
                page: "/effects/glow/index.html".into(),
                folder: Some("/effects/glow/".into()),
            },
            Served {
                page: "/effects/글리치 효과.html".into(),
                folder: None,
            },
        ];
        let at = |u: &str| page_of(&served, u);
        assert_eq!(at("http://ovs-scene.invalid/effects/a.html"), Some(0));
        assert_eq!(
            at("http://ovs-scene.invalid/effects/glow/index.html"),
            Some(1)
        );
        assert_eq!(
            at("http://ovs-scene.invalid/effects/glow/lib/x.js"),
            Some(1)
        );
        assert_eq!(
            at(
                "http://ovs-scene.invalid/effects/%EA%B8%80%EB%A6%AC%EC%B9%98%20%ED%9A%A8%EA%B3%BC.html"
            ),
            Some(2)
        );
        // The host, OVS's libraries, code made at run time, another file: no page.
        assert_eq!(
            at("http://ovs-scene.invalid/__ovs__/effect-host.html"),
            None
        );
        assert_eq!(at("http://ovs-scene.invalid/__ovs__/libs/three.js"), None);
        assert_eq!(at(""), None);
        assert_eq!(at("http://ovs-scene.invalid/effects/glow.js"), None);
    }
}
