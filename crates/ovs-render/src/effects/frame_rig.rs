//! The effect rig frame previews share (`get_frame`, the core's `/api/frame`): one [`EffectRig`] (one browser, launched
//! when a frame is first drawn) for the frames of one project, instead of a browser per frame. A frame takes a permit
//! first, so at most `concurrent` effect frames are drawn at once (the rig has as many pages); the rig closes, browser
//! and all, once no frame has used it for `idle`. It is never used across projects: a frame of another project retires
//! it (closed once the frames still drawing with it end) and makes a new one.
//!
//! The rig's pages are opened with the rig's own token, never a frame's: a worker keeps the token it was opened with,
//! and an idle worker that a finished (or cancelled) frame's token had marked would fail the next frame. A frame's own
//! cancel stops its wait for a permit and drops its drawing (`frame_effect_files`); the workers it held are closed.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::pump::EffectRig;
use crate::scene::{CancellationToken, RenderError};

/// How long the shared rig stays open after its last frame.
pub const FRAME_RIG_IDLE: Duration = Duration::from_secs(30);
/// Effect frames drawn at once.
pub const FRAME_RIG_CONCURRENT: usize = 2;

struct Slot {
    project: PathBuf,
    rig: Arc<EffectRig>,
    /// What the rig's pages are opened with: never cancelled.
    token: CancellationToken,
}

/// See the module doc.
pub struct FrameRig {
    /// The open rig. A plain lock, never held across a wait: [`FrameRig::shut`] (not async) can always take it.
    slot: std::sync::Mutex<Option<Slot>>,
    permits: Arc<Semaphore>,
    concurrent: usize,
    idle: Duration,
    /// Counts every use; an idle close checks nothing used the rig since it was scheduled.
    uses: AtomicU64,
    made: AtomicUsize,
}

/// A frame's hold on the shared rig: its permit and the rig. Dropped (the frame ended, or its request was dropped
/// mid-way), it schedules the idle close: the rig closes after `idle` if no frame used it meanwhile.
pub struct FrameUse {
    pub(crate) rig: Arc<EffectRig>,
    pub(crate) token: CancellationToken,
    owner: std::sync::Weak<FrameRig>,
    _permit: OwnedSemaphorePermit,
}

impl Drop for FrameUse {
    fn drop(&mut self) {
        let Some(me) = self.owner.upgrade() else {
            return;
        };
        // No runtime left (the core is going): nothing to close later, the rig goes with the core.
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let rig = Arc::downgrade(&self.rig);
        let seen = me.uses.load(Ordering::Relaxed);
        let (me, idle) = (Arc::downgrade(&me), me.idle);
        rt.spawn(async move {
            tokio::time::sleep(idle).await;
            let Some(me) = me.upgrade() else { return };
            if me.uses.load(Ordering::Relaxed) != seen {
                return;
            }
            let mut slot = me.slot();
            // Still the open rig, and no frame holds it (the slot's is the only one).
            if slot.as_ref().is_some_and(|s| {
                std::ptr::eq(Arc::as_ptr(&s.rig), rig.as_ptr()) && Arc::strong_count(&s.rig) == 1
            }) && me.uses.load(Ordering::Relaxed) == seen
                && let Some(s) = slot.take()
            {
                drop(slot);
                retire(s.rig);
            }
        });
    }
}

impl FrameRig {
    /// [`FRAME_RIG_CONCURRENT`] frames at once, closed after [`FRAME_RIG_IDLE`].
    pub fn shared() -> Arc<Self> {
        Self::new(FRAME_RIG_CONCURRENT, FRAME_RIG_IDLE)
    }

    pub fn new(concurrent: usize, idle: Duration) -> Arc<Self> {
        let concurrent = concurrent.max(1);
        Arc::new(FrameRig {
            slot: std::sync::Mutex::new(None),
            permits: Arc::new(Semaphore::new(concurrent)),
            concurrent,
            idle,
            uses: AtomicU64::new(0),
            made: AtomicUsize::new(0),
        })
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Slot>> {
        self.slot.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// How many rigs (each one browser at most) were made so far.
    pub fn rigs_made(&self) -> usize {
        self.made.load(Ordering::Relaxed)
    }

    /// The project the open rig serves and whether its browser is running; `None` when none is open.
    pub async fn open(&self) -> Option<(PathBuf, bool)> {
        let slot = self.slot();
        slot.as_ref().map(|s| (s.project.clone(), s.rig.launched()))
    }

    /// Pages the open rig counts (open, or being opened), or `None` when none is open.
    pub async fn pages_open(&self) -> Option<usize> {
        let slot = self.slot();
        slot.as_ref().map(|s| s.rig.pages_open())
    }

    /// A permit (waiting while `concurrent` frames are drawn; `Cancelled` when `cancel` fires first), then the rig of
    /// `project`: the open one when it serves that project, else a new one (the other retired).
    pub async fn take(
        self: &Arc<Self>,
        project: &Path,
        cancel: &CancellationToken,
    ) -> Result<FrameUse, RenderError> {
        let permit = tokio::select! {
            p = self.permits.clone().acquire_owned() => p.map_err(|_| RenderError::Cancelled)?,
            () = cancel.cancelled() => return Err(RenderError::Cancelled),
        };
        self.uses.fetch_add(1, Ordering::Relaxed);
        let mut slot = self.slot();
        if let Some(s) = slot.as_ref().filter(|s| s.project == project) {
            return Ok(FrameUse {
                rig: s.rig.clone(),
                token: s.token.clone(),
                owner: Arc::downgrade(self),
                _permit: permit,
            });
        }
        if let Some(old) = slot.take() {
            retire(old.rig);
        }
        let (rig, token) = (
            Arc::new(EffectRig::new(self.concurrent)),
            CancellationToken::new(),
        );
        self.made.fetch_add(1, Ordering::Relaxed);
        *slot = Some(Slot {
            project: project.to_path_buf(),
            rig: rig.clone(),
            token: token.clone(),
        });
        Ok(FrameUse {
            rig,
            token,
            owner: Arc::downgrade(self),
            _permit: permit,
        })
    }

    /// Holds the open-rig slot for `d` on a thread of its own, as a frame being taken holds it: a test's way to make
    /// [`FrameRig::shut`] meet a busy slot.
    #[doc(hidden)]
    pub fn hold_slot(self: &Arc<Self>, d: Duration) -> std::thread::JoinHandle<()> {
        let me = self.clone();
        std::thread::spawn(move || {
            let _slot = me.slot();
            std::thread::sleep(d);
        })
    }

    /// Lets the open rig go now (the core stops): its browser is killed as soon as no frame holds it (at once when
    /// none does: dropping the last hold kills it). Never waits for a frame; a frame being taken holds the slot only
    /// for a moment, and shut takes it after that (it never skips the rig). A frame taken later makes a new rig.
    pub fn shut(&self) {
        let slot = self.slot().take();
        if let Some(s) = slot {
            match Arc::try_unwrap(s.rig) {
                // Dropped here: `SceneBrowser`'s drop kills Chrome without waiting for a runtime.
                Ok(rig) => drop(rig),
                // Frames still hold it: closed when they end (dropped by the last of them when no runtime is
                // left to close it).
                Err(held) if tokio::runtime::Handle::try_current().is_ok() => retire(held),
                Err(held) => drop(held),
            }
        }
    }
}

/// Closes `rig` once no frame holds it (each holder drops its clone when its frame ends).
fn retire(rig: Arc<EffectRig>) {
    tokio::spawn(async move {
        let mut rig = rig;
        loop {
            match Arc::try_unwrap(rig) {
                Ok(r) => {
                    r.close().await;
                    return;
                }
                Err(back) => {
                    rig = back;
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        }
    });
}
