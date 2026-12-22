//! Work files go once the program that held them has let go, however long a busy GPU keeps it.
use std::os::windows::fs::OpenOptionsExt;
use std::time::{Duration, Instant};

use ovs_media::with_temp_output;

/// An encoder ended while the GPU is busy stays, and holds its file, until the driver has finished with it: longer than
/// the twenty seconds removing it was tried for, so the file stayed for good.
#[tokio::test]
#[ignore = "release: half a minute of waiting"]
async fn release_a_temp_file_held_for_half_a_minute_still_goes() {
    let dir = std::env::temp_dir().join(format!("ovs-held-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut held = None;
    let failed: std::io::Result<()> = with_temp_output(&dir.join("out.mp4"), |tmp| {
        // No sharing at all: nothing can delete it while this handle is open.
        held = Some(
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .share_mode(0)
                .open(tmp)
                .unwrap(),
        );
        async { Err(std::io::Error::other("cancelled")) }
    })
    .await;
    assert!(failed.is_err());
    let files = || std::fs::read_dir(&dir).unwrap().count();
    tokio::time::sleep(Duration::from_secs(28)).await;
    assert_eq!(files(), 1, "it cannot go while it is held");
    drop(held);
    let let_go = Instant::now();
    while files() > 0 && let_go.elapsed() < Duration::from_secs(10) {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(files(), 0, "it is still there");
    let _ = std::fs::remove_dir_all(&dir);
}
