//! Where a video is black because nothing with a picture lies there.
use crate::schema::{Item, Sequence, TrackKind};

/// The stretches (`[start, end)`, in frames) from the start to the end of the last item where no shown video track has
/// a clip, a scene or a nested sequence. A blur or an adjustment clip changes the picture beneath it and has none of
/// its own. The end is the last item of any track that is on, so sound that goes on after the picture counts.
pub fn black_gaps(seq: &Sequence) -> Vec<(i64, i64)> {
    let on = || seq.tracks.iter().filter(|t| !t.muted);
    let total = on().flat_map(|t| &t.items).map(Item::end).max();
    let mut shown: Vec<(i64, i64)> = on()
        .filter(|t| t.kind == TrackKind::Video)
        .flat_map(|t| &t.items)
        .filter(|i| !matches!(i, Item::Blur(_) | Item::Adjustment(_)))
        .map(|i| (i.start(), i.end()))
        .collect();
    shown.sort_unstable();
    let mut gaps = Vec::new();
    let mut at = 0;
    for (start, end) in shown {
        if start > at {
            gaps.push((at, start));
        }
        at = at.max(end);
    }
    if let Some(total) = total.filter(|&t| t > at) {
        gaps.push((at, total));
    }
    gaps
}
