//! Hundreds of short sounds close together, in a folder with a long name: they are all inputs of one ffmpeg, whose command
//! line Windows cuts off at 32,767 characters. Needs ffmpeg (OVS_FFMPEG or PATH).
use ovs_project::Item;

use crate::render_timeline::{
    TempDir, audio_track, clip, ffmpeg_make, prerequisites, render_joined_sound, sound_asset,
    sound_built,
};

#[tokio::test(flavor = "multi_thread")]
async fn hundreds_of_sounds_with_long_names_are_mixed() {
    prerequisites().await;
    let tmp = TempDir::new();
    let folder = tmp.0.join("아주 긴 이름의 폴더_".repeat(5));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("a sound with a name that is as long as such names often are.wav");
    let sound = "aevalsrc='0.4*sin(2*PI*(300*t+200*t*t))':s=48000:d=3";
    ffmpeg_make(&["-f", "lavfi", "-i", sound, "-c:a", "pcm_s16le"], &file).await;
    let asset = sound_asset("a", &file.to_string_lossy().replace('\\', "/"), 3);
    let mut b = sound_built(tmp, vec![asset], vec![]);
    // Two tracks, one a frame and a half behind the other, 300 sounds of four frames on each.
    for (t, from) in [("s0", 0), ("s1", 2)] {
        let items = (0..300).map(|i| {
            let at = (i * 7) % 80;
            let Item::Clip(mut c) = clip(&format!("{t}-{i}"), from + i * 4, "a", at + 4) else {
                unreachable!()
            };
            c.r#in = at;
            Item::Clip(c)
        });
        let track = audio_track(t, items.collect());
        b.seq_mut().tracks.push(track);
    }
    // In chunks of five seconds each has few; in one of a minute they are all in it.
    let few = render_joined_sound(&b, 5.0).await;
    let all = render_joined_sound(&b, 60.0).await;
    assert_eq!(few.len(), all.len());
    let off = (few.iter().zip(&all)).fold(0f32, |m, (a, b)| m.max((a - b).abs()));
    assert!(off < 1e-5, "{off}");
    assert!(all.iter().any(|v| v.abs() > 0.5));
    let req = ovs_render::mix_sound::mix_req(
        std::sync::Arc::new(b.state.clone()),
        &b.seq_id,
        &b.project_dir,
    )
    .await
    .unwrap();
    let mix = ovs_render::mix_sound::measure_mix(&req, |_| {})
        .await
        .unwrap();
    assert!(mix.lufs.is_some_and(|l| l > -30.0), "{mix:?}");
}
