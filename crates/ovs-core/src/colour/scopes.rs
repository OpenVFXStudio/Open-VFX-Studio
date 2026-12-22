//! What the scopes show of a picture, in numbers an agent can work with. The studio draws its own from the preview.
use serde_json::{Value, json};

/// Levels as shares of the range in percent, to one place.
fn pc(v: f64) -> f64 {
    (v / 255.0 * 1000.0).round() / 10.0
}

/// `{luma, red, green, blue}` each `{black, mid, white}` (the levels a hundredth, half and 99 hundredths of the pixels
/// lie at or under), `clipped {black, white}` (the share of the pixels with a channel at an end), `balance {shadows,
/// mids, highlights}` (the mean `[red, green, blue]` of the darkest, middle and lightest third) and `saturation` (the
/// mean difference between a pixel's highest and lowest channel). All in percent; luma is BT.709's.
pub fn read(px: &[[u8; 3]]) -> Value {
    let n = px.len().max(1);
    let luma = |p: &[u8; 3]| {
        0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2])
    };
    let points = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        let at = |s: f64| pc(v.get((s * (n - 1) as f64) as usize).copied().unwrap_or(0.0));
        json!({ "black": at(0.01), "mid": at(0.5), "white": at(0.99) })
    };
    let channel = |c: usize| points(px.iter().map(|p| f64::from(p[c])).collect());
    let share = |f: &dyn Fn(&&[u8; 3]) -> bool| {
        (px.iter().filter(f).count() as f64 / n as f64 * 1000.0).round() / 10.0
    };
    let mut by: Vec<&[u8; 3]> = px.iter().collect();
    by.sort_by(|a, b| luma(a).total_cmp(&luma(b)));
    let third = |i: usize| {
        let part = &by[by.len() * i / 3..by.len() * (i + 1) / 3];
        [0, 1, 2].map(|c| {
            let sum: f64 = part.iter().map(|p| f64::from(p[c])).sum();
            pc(sum / part.len().max(1) as f64)
        })
    };
    let spread: f64 = px
        .iter()
        .map(|p| f64::from(p.iter().max().unwrap_or(&0) - p.iter().min().unwrap_or(&0)))
        .sum();
    json!({
        "luma": points(px.iter().map(luma).collect()),
        "red": channel(0), "green": channel(1), "blue": channel(2),
        "clipped": {
            "black": share(&|p| p.contains(&0)),
            "white": share(&|p| p.contains(&255)),
        },
        "balance": { "shadows": third(0), "mids": third(1), "highlights": third(2) },
        "saturation": pc(spread / n as f64),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_in_numbers() {
        // A third black, a third a warm grey, a third white.
        let px: Vec<[u8; 3]> = [[0, 0, 0], [153, 128, 102], [255, 255, 255]]
            .into_iter()
            .flat_map(|p| vec![p; 100])
            .collect();
        let v = read(&px);
        assert_eq!(v["red"], json!({"black": 0.0, "mid": 60.0, "white": 100.0}));
        assert_eq!(v["clipped"], json!({"black": 33.3, "white": 33.3}));
        assert_eq!(v["balance"]["mids"], json!([60.0, 50.2, 40.0]));
        assert_eq!(v["saturation"], json!(6.7));
        assert_eq!(read(&[])["saturation"], json!(0.0));
    }
}
