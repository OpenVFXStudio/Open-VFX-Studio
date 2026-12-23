//! A file's own pictures: every one at its time, read from any of them on, whatever order they lie in.
use ovs_media::{PicturesOut, Pixels, TempDir, own_pictures, picture_times, probe, seen_size};

const N: usize = 70;

/// Picture `k` is one grey, 3 lighter than the one before.
fn level(k: usize) -> u8 {
    (20 + 3 * k) as u8
}

#[tokio::test]
async fn a_fast_files_pictures_are_read_from_any_of_them_on() {
    let dir = TempDir::new_in(&std::env::temp_dir(), "그림 시간 100%")
        .await
        .unwrap();
    let file = dir.path().join("빠른 것.mp4");
    // Pictures out of order in the file, a key frame only now and then.
    let code = ["-c:v", "mpeg4", "-q:v", "2", "-bf", "2", "-g", "25"];
    let mut to = PicturesOut::coded(&file, (64, 48), Pixels::Rgb, 120.0, &code).unwrap();
    for k in 0..N {
        to.write(&vec![level(k); 64 * 48 * 3]).await.unwrap();
    }
    to.finish().await.unwrap();

    let info = probe(&file).await.unwrap();
    assert_eq!(seen_size(&info), (64, 48));
    let all = picture_times(&file, &info, (0.0, 10.0)).await.unwrap();
    assert_eq!(all.len(), N, "{all:?}");
    for (k, t) in all.iter().enumerate() {
        assert!((t - k as f64 / 120.0).abs() < 1e-3, "{k}: {t}");
    }
    let some = picture_times(&file, &info, (0.0, 0.1)).await.unwrap();
    assert_eq!(some, all[..14], "up to 0.1 s and the one after");

    for first in [0, 1, 24, 26, 61, N - 1] {
        let mut from = own_pictures(&file, &info, &all, first).unwrap();
        let mut k = first;
        while let Some(p) = from.next().await.unwrap() {
            assert!(p[0].abs_diff(level(k)) <= 1, "{first}, {k}: {}", p[0]);
            k += 1;
        }
        assert_eq!(k, N, "from {first}");
    }
}

/// Pixels that are wider than high: the pictures come out as they are seen, a square one square.
#[tokio::test]
async fn pictures_come_out_with_square_pixels() {
    let dir = TempDir::new_in(&std::env::temp_dir(), "square pixels")
        .await
        .unwrap();
    let file = dir.path().join("wide.mkv");
    let code = ["-vf", "setsar=4/3", "-c:v", "mpeg4", "-q:v", "2"];
    let mut to = PicturesOut::coded(&file, (48, 48), Pixels::Rgb, 30.0, &code).unwrap();
    // The left half white.
    let picture: Vec<u8> = (0..48 * 48)
        .flat_map(|i| [if i % 48 < 24 { 255 } else { 0 }; 3])
        .collect();
    for _ in 0..3 {
        to.write(&picture).await.unwrap();
    }
    to.finish().await.unwrap();

    let info = probe(&file).await.unwrap();
    assert_eq!(seen_size(&info), (64, 48));
    let all = picture_times(&file, &info, (0.0, 1.0)).await.unwrap();
    let mut from = own_pictures(&file, &info, &all, 1).unwrap();
    let mut n = 0;
    while let Some(p) = from.next().await.unwrap() {
        assert_eq!(p.len(), 64 * 48 * 3);
        let row = &p[64 * 3 * 24..];
        assert!(
            row[28 * 3] > 230 && row[36 * 3] < 25,
            "{:?}",
            &row[..64 * 3]
        );
        n += 1;
    }
    assert_eq!(n, 2);
}
