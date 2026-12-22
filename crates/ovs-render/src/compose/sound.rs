//! What the mixer's strips and a clip's sound settings do to a layer in the filter graph.
use ovs_project::sound::{MixStep, mix_matrix};

/// A number as the graph writes it: six places, no trailing zeros.
fn six(v: f64) -> String {
    let v = (v * 1e6).round() / 1e6;
    crate::js::js_num(if v == 0.0 { 0.0 } else { v })
}

/// The filters of the strips a layer passes: one gain when both sides stay apart and get the same, else the 2×2 mix
/// they work out to. Nothing for no strips, so a project without a mixer keeps its text. Neither filter remembers
/// anything, so a chunk's cut leaves no trace.
pub fn strip_filters(mix: &[MixStep]) -> Vec<String> {
    if mix.is_empty() {
        return vec![];
    }
    let [a, b, c, d] = mix_matrix(mix).map(six);
    if b == "0" && c == "0" && a == d {
        return if a == "1" {
            vec![]
        } else {
            vec![format!("volume={a}")]
        };
    }
    vec![format!("pan=stereo|c0={a}*c0+{b}*c1|c1={c}*c0+{d}*c1")]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(db: f64, pan: f64) -> MixStep {
        MixStep::new(Some(db), Some(pan)).unwrap()
    }

    #[test]
    fn strips_become_one_filter() {
        assert_eq!(strip_filters(&[]), Vec::<String>::new());
        assert_eq!(strip_filters(&[step(-6.0, 0.0)]), ["volume=0.501187"]);
        assert_eq!(
            strip_filters(&[step(-6.0, 0.0), step(6.0, 0.0)]),
            Vec::<String>::new()
        );
        assert_eq!(
            strip_filters(&[step(0.0, -1.0), step(-20.0, 0.0)]),
            ["pan=stereo|c0=0.1*c0+0.1*c1|c1=0*c0+0*c1"]
        );
    }
}
