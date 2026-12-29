//! Which version of the model guide's rules an agent-made family was written by (spec
//! 2026-12-15-family-rules-version-design.md in ovs-dev). Updating OVS changes the engine, never a family's own
//! `family.py`: a family written before a rule was added keeps the old code until its agent updates it. `write_family`
//! stamps [`FAMILY_RULES`] into the family; [`behind`] says what changed since a family's number.

/// The current version of the rules (guide topic `bring-models-in`, its "Rules history").
pub const FAMILY_RULES: u32 = 6;

/// What each version of the rules added, oldest first. Version 1 is everything before 0.1.3. The guide's "Rules
/// history" lists the same lines (a test keeps them in step).
pub const HISTORY: &[(u32, &str)] = &[
    (
        2,
        "Free a part used once per run (a big text encoder) with report.drop after its use; read GGUF files \
         memory-mapped; hooks follow the run's current pipeline.",
    ),
    (
        3,
        "Free such a part at the first step after its use on every input path; encoders and decoders retry on \
         out-of-memory (park the rest, then tiles); try every input path.",
    ),
    (
        4,
        "Give the denoiser a format the GPU multiplies (fp8 through ovs_engine.fastlinear; GGUF only where fp8 does \
         not fit); park a GGUF part after its use instead of dropping it; cache the encoded prompt with report.cached; \
         call report.attention on the denoiser; merge speed LoRAs once; report phases and steps (report.phase, \
         report.step); no empty_cache or gc.collect on the normal path; keep the model card's quality settings and \
         offer a fast path only as an option.",
    ),
    (
        5,
        "A fast path (a Turbo or Lightning LoRA, fewer steps) is a choice input marked ask, its default the model \
         card's quality and its hint saying what each option is, who made it, what gets worse and how much faster; \
         the agent asks the user before the first run.",
    ),
    (
        6,
        "Give the user every input and setting the makers' model takes (first and last picture, reference pictures, \
         clips and sounds, a negative prompt, length, size, seed), not only those the first request needs; what stays \
         out goes in notes.leavesOut, with why.",
    ),
];

/// The lines of every version newer than `rules` (a family without a number counts as 1).
pub fn behind(rules: Option<u32>) -> Vec<&'static str> {
    let have = rules.unwrap_or(1);
    HISTORY
        .iter()
        .filter(|(n, _)| *n > have)
        .map(|(_, line)| *line)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_family_without_a_number_is_behind_every_version_and_the_current_one_by_none() {
        assert_eq!(behind(None).len(), HISTORY.len());
        assert_eq!(
            behind(Some(2)),
            vec![HISTORY[1].1, HISTORY[2].1, HISTORY[3].1, HISTORY[4].1]
        );
        assert_eq!(behind(Some(5)), vec![HISTORY[4].1]);
        assert_eq!(FAMILY_RULES, 6, "rule 6: every input the model takes");
        assert!(behind(Some(FAMILY_RULES)).is_empty());
    }

    #[test]
    fn the_history_ends_at_the_current_number() {
        assert_eq!(HISTORY.last().map(|(n, _)| *n), Some(FAMILY_RULES));
    }

    #[test]
    fn the_guide_lists_the_same_history() {
        let guide =
            include_str!("../../../../playbooks/guide/bring-models-in.md").replace("\r\n", "\n");
        let guide = guide.split_whitespace().collect::<Vec<_>>().join(" ");
        for (n, line) in HISTORY {
            let want = format!("{n}: {line}");
            assert!(
                guide.contains(&want),
                "the guide's Rules history misses: {want}"
            );
        }
    }
}
