//! The order write, flush, rename, and what a failure leaves.
use std::fs;
use std::path::PathBuf;

use ovs_disk::watch::{Step, Watch};
use ovs_disk::{flush, publish, write_whole};

struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Tmp {
        let d = std::env::temp_dir().join(format!("ovs-disk {tag} {}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn names(d: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(d)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn a_file_is_flushed_before_it_gets_its_name() {
    let t = Tmp::new("순서");
    let w = Watch::below(&t.0);
    let f = t.0.join("새 폴더").join("project.json");
    write_whole(&f, "one").unwrap();
    write_whole(&f, "two").unwrap();
    assert_eq!(fs::read_to_string(&f).unwrap(), "two");
    assert_eq!(names(f.parent().unwrap()), ["project.json"]);
    let steps = w.steps();
    assert_eq!(steps.len(), 4, "{steps:?}");
    for pair in steps.chunks(2) {
        let [Step::Flush(tmp), Step::Rename { from, to }] = pair else {
            panic!("{pair:?}");
        };
        assert_eq!((tmp, to), (from, &f));
    }
    assert!(w.flushed_then_renamed(&f));
}

#[test]
fn a_failed_flush_keeps_the_old_file_and_leaves_nothing_beside_it() {
    let t = Tmp::new("fail");
    let f = t.0.join("a.json");
    write_whole(&f, "old").unwrap();
    let w = Watch::below(&t.0);
    w.fail_flushes(|_| true);
    assert!(write_whole(&f, "new").is_err());
    assert_eq!(fs::read_to_string(&f).unwrap(), "old");
    assert_eq!(names(&t.0), ["a.json"]);
}

#[test]
fn a_folder_is_published_once_every_file_in_it_is_flushed() {
    let t = Tmp::new("folder");
    let from = t.0.join(".partial");
    fs::create_dir_all(from.join("refs")).unwrap();
    fs::write(from.join("style.json"), "{}").unwrap();
    fs::write(from.join("refs").join("a.png"), "x").unwrap();
    let to = t.0.join("noir");
    let w = Watch::below(&t.0);
    publish(&from, &to).unwrap();
    assert!(w.flushed(&from.join("style.json")));
    assert!(w.flushed(&from.join("refs").join("a.png")));
    assert!(matches!(w.steps().last(), Some(Step::Rename { .. })));
    assert_eq!(
        fs::read_to_string(to.join("refs").join("a.png")).unwrap(),
        "x"
    );
}

/// A read-only file is not being written by anyone here: nothing to wait for, and not an error.
#[test]
fn a_read_only_file_is_left_as_it_is() {
    let t = Tmp::new("ro");
    let f = t.0.join("a.wav");
    fs::write(&f, "x").unwrap();
    let mut p = fs::metadata(&f).unwrap().permissions();
    p.set_readonly(true);
    fs::set_permissions(&f, p.clone()).unwrap();
    assert!(flush(&f).is_ok());
    #[allow(clippy::permissions_set_readonly_false)]
    p.set_readonly(false);
    fs::set_permissions(&f, p).unwrap();
    assert!(flush(&t.0.join("gone")).is_err());
}

/// What a power cut leaves of a file that was not flushed: nothing, zeros, or its start and then zeros.
#[test]
fn a_file_left_as_zeros_has_no_bytes() {
    let t = Tmp::new("bytes");
    let f = t.0.join("v.mkv");
    let mut whole = vec![7u8; 20_000];
    assert!(!ovs_disk::has_bytes(&f), "not there");
    for (bytes, has) in [
        (vec![], false),
        (vec![0; 20_000], false),
        ([vec![7; 10_000], vec![0; 10_000]].concat(), false),
        (vec![7; 10], true),
    ] {
        fs::write(&f, &bytes).unwrap();
        assert_eq!(ovs_disk::has_bytes(&f), has, "{} bytes", bytes.len());
    }
    whole[9_000..11_000].fill(0);
    fs::write(&f, whole).unwrap();
    assert!(ovs_disk::has_bytes(&f), "zeros in the middle are its own");
}
