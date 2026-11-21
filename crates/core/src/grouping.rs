//! Grouping of assets for comparison (ARCHITECTURE.md §9).

use crate::model::AssetId;

/// The minimal information about a photo needed for time-based grouping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shot {
    pub asset: AssetId,
    /// Capture time, Unix milliseconds.
    pub taken_at_ms: i64,
}

/// Split shots into bursts: maximal runs where each shot was taken at most
/// `max_gap_ms` after the previous one.
///
/// - `shots` may be in any order.
/// - Only bursts with **two or more** shots are returned (a single photo is not a group).
/// - Bursts are returned in chronological order, and each burst's assets too.
///
/// 🦀 Phase 1 exercise: implement this, then remove the `#[ignore]` on the tests below
///    and run `cargo test -p kerpic-core grouping`.
///    Hints: `slice::to_vec` + `sort_by_key`, `Iterator::windows` or a simple loop,
///    and remember the "two or more" rule.
pub fn bursts(shots: &[Shot], max_gap_ms: i64) -> Vec<Vec<AssetId>> {
    let _ = (shots, max_gap_ms);
    todo!("Phase 1 exercise: grouping::bursts")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(id: i64, t: i64) -> Shot {
        Shot {
            asset: AssetId(id),
            taken_at_ms: t,
        }
    }

    fn ids(groups: Vec<Vec<AssetId>>) -> Vec<Vec<i64>> {
        groups
            .into_iter()
            .map(|g| g.into_iter().map(|a| a.0).collect())
            .collect()
    }

    #[test]
    #[ignore = "exercise: implement grouping::bursts"]
    fn empty_input_gives_no_bursts() {
        assert!(bursts(&[], 2_000).is_empty());
    }

    #[test]
    #[ignore = "exercise: implement grouping::bursts"]
    fn single_shots_are_not_bursts() {
        let shots = [shot(1, 0), shot(2, 10_000), shot(3, 20_000)];
        assert!(bursts(&shots, 2_000).is_empty());
    }

    #[test]
    #[ignore = "exercise: implement grouping::bursts"]
    fn splits_on_gaps_larger_than_threshold() {
        let shots = [
            shot(1, 0),
            shot(2, 500),
            shot(3, 2_500), // gap 2000 → same burst (inclusive)
            shot(4, 10_000),
            shot(5, 30_000),
            shot(6, 30_100),
        ];
        assert_eq!(ids(bursts(&shots, 2_000)), vec![vec![1, 2, 3], vec![5, 6]]);
    }

    #[test]
    #[ignore = "exercise: implement grouping::bursts"]
    fn input_order_does_not_matter() {
        let shots = [shot(6, 30_100), shot(2, 500), shot(5, 30_000), shot(1, 0)];
        assert_eq!(ids(bursts(&shots, 2_000)), vec![vec![1, 2], vec![5, 6]]);
    }
}
