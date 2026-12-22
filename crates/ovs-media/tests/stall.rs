//! The stall guard of [`run`]: a program that uses no CPU and whose output does not grow is ended; one that does
//! either, however slowly, is left alone. The programs are copies of this test binary running one of the `stand_in_*`
//! tests below (no ffmpeg needed), with the output file as the last argument like ffmpeg's.
use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use ovs_media::{MediaError, RunOpts, run};

const LIMIT: Duration = Duration::from_secs(2);
/// How long the working stand-ins work: well past the limit.
const WORK: Duration = Duration::from_secs(5);
const OUT_EXT: &str = "stand-in";

fn out_file(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("ovs-stall-{name}-{}.{OUT_EXT}", std::process::id()))
}

async fn run_stand_in(name: &str) -> (Result<(), MediaError>, Duration) {
    let out = out_file(name.trim_start_matches("stall::"));
    let args: Vec<OsString> = vec![
        "--exact".into(),
        "--ignored".into(),
        "--nocapture".into(),
        name.into(),
        out.clone().into(),
    ];
    let opts = RunOpts {
        stall_limit: Some(LIMIT),
        ..Default::default()
    };
    let began = Instant::now();
    let r = tokio::time::timeout(
        Duration::from_secs(20),
        run(&std::env::current_exe().unwrap(), &args, opts),
    )
    .await
    .expect("the run ends by itself");
    let _ = std::fs::remove_file(&out);
    (r.map(|_| ()), began.elapsed())
}

/// The output file a stand-in was given; `None` when run by hand (`--ignored`), which does nothing.
fn given_out() -> Option<PathBuf> {
    let p = PathBuf::from(std::env::args_os().next_back()?);
    (p.extension()? == OUT_EXT).then_some(p)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_does_nothing_is_ended_with_a_clear_error() {
    let (r, took) = run_stand_in("stall::stand_in_idle").await;
    let e = r.unwrap_err();
    assert!(matches!(e, MediaError::Stalled { .. }), "{e:?}");
    assert!(
        e.to_string()
            .contains("used no CPU and wrote nothing for 2 seconds"),
        "{e}"
    );
    assert!(took >= LIMIT, "{took:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_works_without_writing_is_left_alone() {
    let (r, took) = run_stand_in("stall::stand_in_busy").await;
    r.unwrap();
    assert!(took >= WORK, "{took:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_writes_with_hardly_any_cpu_is_left_alone() {
    let (r, took) = run_stand_in("stall::stand_in_writer").await;
    r.unwrap();
    assert!(took >= WORK, "{took:?}");
}

#[test]
#[ignore = "a stand-in program the tests above start"]
fn stand_in_idle() {
    if given_out().is_some() {
        std::thread::sleep(Duration::from_secs(60));
    }
}

/// Busy a quarter of the time, as an encoder waiting on a loaded machine.
#[test]
#[ignore = "a stand-in program the tests above start"]
fn stand_in_busy() {
    let began = Instant::now();
    while given_out().is_some() && began.elapsed() < WORK {
        let spin = Instant::now();
        while spin.elapsed() < Duration::from_millis(50) {
            std::hint::spin_loop();
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

#[test]
#[ignore = "a stand-in program the tests above start"]
fn stand_in_writer() {
    let Some(out) = given_out() else { return };
    let mut f = std::fs::File::create(out).unwrap();
    let began = Instant::now();
    while began.elapsed() < WORK {
        f.write_all(&[0; 16]).unwrap();
        std::thread::sleep(Duration::from_millis(500));
    }
}
