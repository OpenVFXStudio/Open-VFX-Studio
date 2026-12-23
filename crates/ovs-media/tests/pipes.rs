//! Pictures written and read back are the same to the byte, also with odd sides and a name no program likes.
use ovs_media::{PicturesIn, PicturesOut, Pixels, TempDir};

fn picture(k: usize, bytes: usize) -> Vec<u8> {
    (0..bytes).map(|i| (i * 7 + k * 31) as u8).collect()
}

#[tokio::test]
async fn pictures_come_back_as_they_were() {
    let dir = TempDir::new_in(&std::env::temp_dir(), "그림 100% pipes")
        .await
        .unwrap();
    for (name, as_, size) in [
        ("rgb.mkv", Pixels::Rgb, (37, 23)),
        ("grey.mkv", Pixels::Grey, (64, 36)),
    ] {
        let file = dir.path().join(name);
        let bytes = as_.bytes(size);
        let mut to = PicturesOut::create(&file, size, as_, 29.97).unwrap();
        for k in 0..5 {
            to.write(&picture(k, bytes)).await.unwrap();
        }
        to.finish().await.unwrap();
        let mut from = PicturesIn::of(&file, size, as_).unwrap();
        for k in 0..5 {
            assert!(
                from.next().await.unwrap().unwrap() == picture(k, bytes),
                "{name} {k}"
            );
        }
        assert!(from.next().await.unwrap().is_none());
        assert!(from.next().await.unwrap().is_none());
    }
}

/// ffmpeg ends while pictures are still written into it (a full disk, a folder gone): what it said, not that its pipe closed.
#[tokio::test]
async fn a_file_that_cannot_be_written_says_why() {
    let file = std::env::temp_dir().join("ovs-pipes-no-folder/그림.mkv");
    let mut to = PicturesOut::create(&file, (640, 360), Pixels::Rgb, 30.0).unwrap();
    let one = picture(0, Pixels::Rgb.bytes((640, 360)));
    let e = loop {
        if let Err(e) = to.write(&one).await {
            break e.to_string();
        }
    };
    assert!(e.contains("No such file"), "{e}");
}

#[tokio::test]
async fn a_file_that_does_not_read_says_why() {
    let file = std::env::temp_dir().join("ovs-pipes-not-there.mkv");
    let mut from = PicturesIn::of(&file, (8, 8), Pixels::Rgb).unwrap();
    let e = from.next().await.unwrap_err().to_string();
    assert!(e.contains("No such file"), "{e}");
}
