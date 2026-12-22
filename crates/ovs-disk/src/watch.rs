//! For tests: what was flushed and renamed below a folder, in order, and flushes that fail. Costs one atomic read when
//! nobody watches.
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Flush(PathBuf),
    Rename { from: PathBuf, to: PathBuf },
}

type Fails = Box<dyn Fn(&Path) -> bool + Send>;

struct Seen {
    dir: PathBuf,
    steps: Mutex<Vec<Step>>,
    fails: Mutex<Option<Fails>>,
}

static WATCHING: AtomicUsize = AtomicUsize::new(0);
static ALL: Mutex<Vec<Arc<Seen>>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Watches the files below a folder until dropped.
#[doc(hidden)]
pub struct Watch(Arc<Seen>);

impl Watch {
    pub fn below(dir: &Path) -> Watch {
        let seen = Arc::new(Seen {
            dir: dir.to_path_buf(),
            steps: Mutex::default(),
            fails: Mutex::default(),
        });
        lock(&ALL).push(seen.clone());
        WATCHING.fetch_add(1, Ordering::SeqCst);
        Watch(seen)
    }

    pub fn steps(&self) -> Vec<Step> {
        lock(&self.0.steps).clone()
    }

    /// From now on, a flush of a file `which` picks fails, as on a broken disk.
    pub fn fail_flushes(&self, which: impl Fn(&Path) -> bool + Send + 'static) {
        *lock(&self.0.fails) = Some(Box::new(which));
    }

    /// Whether a file or folder named `to` got its name only after what it holds was flushed.
    pub fn flushed_then_renamed(&self, to: &Path) -> bool {
        let steps = self.steps();
        let Some((at, from)) = steps.iter().enumerate().rev().find_map(|(i, s)| match s {
            Step::Rename { from, to: t } if t == to => Some((i, from)),
            _ => None,
        }) else {
            return false;
        };
        steps[..at]
            .iter()
            .any(|s| matches!(s, Step::Flush(p) if p.starts_with(from)))
    }

    /// Whether the file `path` itself was flushed.
    pub fn flushed(&self, path: &Path) -> bool {
        self.steps().contains(&Step::Flush(path.to_path_buf()))
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        lock(&ALL).retain(|s| !Arc::ptr_eq(s, &self.0));
        WATCHING.fetch_sub(1, Ordering::SeqCst);
    }
}

fn watchers(path: &Path) -> Vec<Arc<Seen>> {
    if WATCHING.load(Ordering::Relaxed) == 0 {
        return Vec::new();
    }
    let all = lock(&ALL);
    all.iter()
        .filter(|s| path.starts_with(&s.dir))
        .cloned()
        .collect()
}

pub(crate) fn flushing(path: &Path) -> io::Result<()> {
    for s in watchers(path) {
        if lock(&s.fails).as_ref().is_some_and(|f| f(path)) {
            return Err(io::Error::other("injected flush failure"));
        }
        lock(&s.steps).push(Step::Flush(path.to_path_buf()));
    }
    Ok(())
}

pub(crate) fn renamed(from: &Path, to: &Path) {
    for s in watchers(to) {
        lock(&s.steps).push(Step::Rename {
            from: from.to_path_buf(),
            to: to.to_path_buf(),
        });
    }
}
