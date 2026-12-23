//! A file of the home that is asked for all the time and seldom changes: it is read once, and again when it changed.
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// Two writes within one tick of the file system's clock leave the same time: what was written just now is not kept.
const FRESH: Duration = Duration::from_millis(100);

type Stamp = (SystemTime, u64);

#[derive(Debug)]
pub(super) struct Once<T>(Mutex<Option<(Stamp, Arc<T>)>>);

impl<T> Default for Once<T> {
    fn default() -> Self {
        Once(Mutex::new(None))
    }
}

impl<T: Default> Once<T> {
    /// What `read` makes of `file`; the default when there is none.
    pub fn get(&self, file: &Path, read: impl FnOnce() -> T) -> Arc<T> {
        let stamp = std::fs::metadata(file)
            .ok()
            .and_then(|m| Some((m.modified().ok()?, m.len())));
        let Some(stamp) = stamp else {
            return Default::default();
        };
        let mut kept = self.0.lock().unwrap();
        if let Some((_, had)) = kept.as_ref().filter(|(of, _)| *of == stamp) {
            return had.clone();
        }
        let new = Arc::new(read());
        // (A time in the future is an old one of a clock that was wrong.)
        let fresh = stamp.0.elapsed().is_ok_and(|age| age < FRESH);
        *kept = (!fresh).then(|| (stamp, new.clone()));
        new
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_read_again_only_when_it_changed() {
        let dir = std::env::temp_dir().join(format!("ovs-once-{}", crate::jobs::random_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("list.json");
        let (once, reads) = (Once::<String>::default(), std::cell::Cell::new(0));
        let get = || {
            let text = once.get(&file, || {
                reads.set(reads.get() + 1);
                std::fs::read_to_string(&file).unwrap()
            });
            text.to_string()
        };
        assert_eq!((get().as_str(), reads.get()), ("", 0));
        std::fs::write(&file, "one").unwrap();
        assert_eq!(get(), "one");
        // As long as the first, and right after it.
        std::fs::write(&file, "two").unwrap();
        assert_eq!(get(), "two");
        std::thread::sleep(FRESH * 2);
        assert_eq!(get(), "two");
        let before = reads.get();
        assert_eq!((get().as_str(), reads.get()), ("two", before));
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(get(), "");
    }
}
