//! A provider's score: how well a source's own ranker met a query, on the scale the surface that
//! merges several sources reads.

use crate::{FieldWeight, ListIndex, MatchTier};

/// Top of every provider's ranker-derived score.
pub const MAX_PROVIDER_SCORE: i32 = 100;

/// One searchable field and its weight, as the shared ranker takes it.
pub type RankField<'a> = (&'a str, FieldWeight);

/// A field rank on the provider scale.
#[must_use]
pub fn provider_score(rank: i32) -> i32 {
    let perfect = MatchTier::Prefix.percent();
    rank.clamp(0, perfect)
        .saturating_mul(MAX_PROVIDER_SCORE)
        .checked_div(perfect)
        .unwrap_or(MAX_PROVIDER_SCORE)
}

/// The shared ranker's rank of `fields` for `needle`, on the provider scale.
#[must_use]
pub fn rank_fields(needle: &str, fields: &[RankField<'_>]) -> Option<i32> {
    ListIndex::default()
        .ranks(needle, [fields.iter().copied()])
        .into_iter()
        .next()
        .flatten()
        .map(provider_score)
}
