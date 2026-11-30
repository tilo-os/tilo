//! Structural diffs between two versions of the same resource.
//!
//! Items in a resource keep their identity across every edit, so two versions
//! align by id rather than by fuzzy content matching: [`align`] pairs the
//! items both versions hold and names the ones only one side has. Text within
//! a paired item diffs by character ([`text_runs`]).

use std::collections::HashMap;
use std::hash::Hash;

use serde::{Deserialize, Serialize};

/// One step of an alignment of two keyed sequences, in reading order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step<'a, K> {
    /// Present in both versions, in the same relative order.
    Both(&'a K),
    /// Only in the old version (removed, or moved out of order).
    OldOnly(&'a K),
    /// Only in the new version (added, or moved out of order).
    NewOnly(&'a K),
}

/// Align two sequences of item ids: the longest run of ids both keep in the
/// same order is [`Step::Both`], the rest is removed or added. Between two
/// kept ids, the removed ones come first.
///
/// Ids are expected to be unique within each sequence (a repeated id pairs
/// once). Common leading and trailing runs are paired directly, so the usual
/// local edit costs as much as the edit; the middle aligns in
/// `O(n log n)` as the longest increasing run of new positions.
pub fn align<'a, K: Eq + Hash>(old: &'a [K], new: &'a [K]) -> Vec<Step<'a, K>> {
    let (prefix, suffix) = crate::text::common_ends(old, new);
    let (old_rest, new_rest) = (
        old.get(prefix..).unwrap_or(&[]),
        new.get(prefix..).unwrap_or(&[]),
    );
    let old_mid = old_rest
        .get(..old_rest.len().saturating_sub(suffix))
        .unwrap_or(&[]);
    let new_mid = new_rest
        .get(..new_rest.len().saturating_sub(suffix))
        .unwrap_or(&[]);

    let mut steps = Vec::with_capacity(old.len().max(new.len()));
    steps.extend(old.get(..prefix).unwrap_or(&[]).iter().map(Step::Both));

    let mut position: HashMap<&K, usize> = HashMap::with_capacity(new_mid.len());
    for (index, key) in new_mid.iter().enumerate() {
        position.entry(key).or_insert(index);
    }
    let targets: Vec<Option<usize>> = old_mid
        .iter()
        .map(|key| position.get(key).copied())
        .collect();
    let pairs = increasing_pairs(&targets);
    let (mut next_old, mut next_new) = (0usize, 0usize);
    for (old_index, new_index) in pairs {
        steps.extend(
            old_mid
                .get(next_old..old_index)
                .unwrap_or(&[])
                .iter()
                .map(Step::OldOnly),
        );
        steps.extend(
            new_mid
                .get(next_new..new_index)
                .unwrap_or(&[])
                .iter()
                .map(Step::NewOnly),
        );
        if let Some(key) = new_mid.get(new_index) {
            steps.push(Step::Both(key));
        }
        next_old = old_index.saturating_add(1);
        next_new = new_index.saturating_add(1);
    }
    steps.extend(
        old_mid
            .get(next_old..)
            .unwrap_or(&[])
            .iter()
            .map(Step::OldOnly),
    );
    steps.extend(
        new_mid
            .get(next_new..)
            .unwrap_or(&[])
            .iter()
            .map(Step::NewOnly),
    );
    steps.extend(
        old_rest
            .get(old_rest.len().saturating_sub(suffix)..)
            .unwrap_or(&[])
            .iter()
            .map(Step::Both),
    );
    steps
}

/// `(old index, new index)` of one longest strictly increasing run of the
/// present `targets`, in order.
fn increasing_pairs(targets: &[Option<usize>]) -> Vec<(usize, usize)> {
    let mut tails: Vec<usize> = Vec::new();
    let mut previous: Vec<Option<usize>> = vec![None; targets.len()];
    for (index, target) in targets.iter().enumerate() {
        let Some(target) = *target else { continue };
        let slot = tails.partition_point(|&tail| {
            targets
                .get(tail)
                .copied()
                .flatten()
                .is_some_and(|t| t < target)
        });
        if let Some(before) = slot.checked_sub(1)
            && let Some(link) = previous.get_mut(index)
        {
            *link = tails.get(before).copied();
        }
        if slot == tails.len() {
            tails.push(index);
        } else if let Some(tail) = tails.get_mut(slot) {
            *tail = index;
        }
    }
    let mut chain = Vec::with_capacity(tails.len());
    let mut cursor = tails.last().copied();
    while let Some(index) = cursor {
        if let Some(Some(target)) = targets.get(index) {
            chain.push((index, *target));
        }
        cursor = previous.get(index).copied().flatten();
    }
    chain.reverse();
    chain
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextRun {
    pub op: RunOp,
    pub text: String,
}

/// The kind of a [`TextRun`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunOp {
    Equal,
    Insert,
    Delete,
}

/// Above this many differing characters a text diff falls back to a coarse
/// whole-span replace, so a pathologically long edit can't drive the
/// quadratic character alignment.
const RUN_DIFF_CHAR_CAP: usize = 8_192;
const MAX_HALF_EDITS: usize = 1_024;

/// Character-level diff of two texts into `Equal`/`Insert`/`Delete` runs: the
/// common start and end are equal, the span between them aligns by longest
/// common subsequence (or, past a size cap, is replaced whole).
pub fn text_runs(old: &str, new: &str) -> Vec<TextRun> {
    let a: Vec<char> = old.chars().collect();
    let b: Vec<char> = new.chars().collect();
    let (prefix, suffix) = crate::text::common_ends(&a, &b);
    let a_mid = a.get(prefix..a.len().saturating_sub(suffix)).unwrap_or(&[]);
    let b_mid = b.get(prefix..b.len().saturating_sub(suffix)).unwrap_or(&[]);

    let mut ops: Vec<(RunOp, char)> = Vec::with_capacity(a.len().max(b.len()));
    ops.extend(
        a.get(..prefix)
            .unwrap_or(&[])
            .iter()
            .map(|c| (RunOp::Equal, *c)),
    );
    if a_mid.len() > RUN_DIFF_CHAR_CAP || b_mid.len() > RUN_DIFF_CHAR_CAP {
        ops.extend(a_mid.iter().map(|c| (RunOp::Delete, *c)));
        ops.extend(b_mid.iter().map(|c| (RunOp::Insert, *c)));
    } else {
        ops.extend(lcs_char_ops(a_mid, b_mid));
    }
    ops.extend(
        a.get(a.len().saturating_sub(suffix)..)
            .unwrap_or(&[])
            .iter()
            .map(|c| (RunOp::Equal, *c)),
    );
    coalesce(ops)
}

fn lcs_char_ops(old: &[char], new: &[char]) -> Vec<(RunOp, char)> {
    let mut ops = Vec::with_capacity(old.len().max(new.len()));
    let (mut vf, mut vb) = (Vec::new(), Vec::new());
    conquer(old, new, &mut vf, &mut vb, &mut ops);
    ops
}
fn conquer(
    old: &[char],
    new: &[char],
    vf: &mut Vec<isize>,
    vb: &mut Vec<isize>,
    ops: &mut Vec<(RunOp, char)>,
) {
    let (pre, suf) = crate::text::common_ends(old, new);
    ops.extend(
        old.get(..pre)
            .unwrap_or(&[])
            .iter()
            .map(|&c| (RunOp::Equal, c)),
    );
    let a = old.get(pre..old.len().saturating_sub(suf)).unwrap_or(&[]);
    let b = new.get(pre..new.len().saturating_sub(suf)).unwrap_or(&[]);
    if a.is_empty() {
        ops.extend(b.iter().map(|&c| (RunOp::Insert, c)));
    } else if b.is_empty() {
        ops.extend(a.iter().map(|&c| (RunOp::Delete, c)));
    } else if let Some((x, y, u, v)) = middle_snake(a, b, vf, vb) {
        conquer(
            a.get(..x).unwrap_or(&[]),
            b.get(..y).unwrap_or(&[]),
            vf,
            vb,
            ops,
        );
        ops.extend(
            a.get(x..u)
                .unwrap_or(&[])
                .iter()
                .map(|&c| (RunOp::Equal, c)),
        );
        conquer(
            a.get(u..).unwrap_or(&[]),
            b.get(v..).unwrap_or(&[]),
            vf,
            vb,
            ops,
        );
    } else {
        ops.extend(a.iter().map(|&c| (RunOp::Delete, c)));
        ops.extend(b.iter().map(|&c| (RunOp::Insert, c)));
    }
    ops.extend(
        old.get(old.len().saturating_sub(suf)..)
            .unwrap_or(&[])
            .iter()
            .map(|&c| (RunOp::Equal, c)),
    );
}
#[allow(
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::arithmetic_side_effects,
    reason = "Myers diagonals are bounded by RUN_DIFF_CHAR_CAP <= 8192"
)]
fn middle_snake(
    old: &[char],
    new: &[char],
    vf: &mut Vec<isize>,
    vb: &mut Vec<isize>,
) -> Option<(usize, usize, usize, usize)> {
    let (n, m) = (old.len() as isize, new.len() as isize);
    let (delta, max_d) = (n - m, ((n + m + 1) / 2).min(MAX_HALF_EDITS as isize));
    let (odd, off) = ((delta & 1) != 0, max_d + 1);
    let get = |v: &[isize], k: isize| v.get((off + k) as usize).copied().unwrap_or(-1);
    let set = |v: &mut [isize], k: isize, val: isize| {
        if let Some(cell) = v.get_mut((off + k) as usize) {
            *cell = val;
        }
    };
    for v in [&mut *vf, &mut *vb] {
        v.clear();
        v.resize((2 * off + 2) as usize, -1);
        set(v, 1, 0);
    }
    let pick = |v: &[isize], k: isize, d: isize| {
        let left = if k > -d && get(v, k - 1) >= 0 {
            get(v, k - 1) + 1
        } else {
            -1
        };
        left.max(if k < d { get(v, k + 1) } else { -1 })
    };
    for d in 0..=max_d {
        for k in (-d..=d).step_by(2) {
            let mut x = pick(vf, k, d);
            let mut y = x - k;
            if x < 0 || x > n || y < 0 || y > m {
                continue;
            }
            let (x0, y0) = (x, y);
            while x < n
                && y < m
                && old
                    .get(x as usize)
                    .is_some_and(|c| new.get(y as usize) == Some(c))
            {
                (x, y) = (x + 1, y + 1);
            }
            set(vf, k, x);
            let bk = delta - k;
            if odd && bk >= -(d - 1) && bk < d && get(vb, bk) >= 0 && x + get(vb, bk) >= n {
                return Some((x0 as usize, y0 as usize, x as usize, y as usize));
            }
        }
        for k in (-d..=d).step_by(2) {
            let mut bx = pick(vb, k, d);
            let mut by = bx - k;
            if bx < 0 || bx > n || by < 0 || by > m {
                continue;
            }
            let (bx0, by0) = (bx, by);
            while bx < n
                && by < m
                && old
                    .get((n - 1 - bx) as usize)
                    .is_some_and(|c| new.get((m - 1 - by) as usize) == Some(c))
            {
                (bx, by) = (bx + 1, by + 1);
            }
            set(vb, k, bx);
            let fk = delta - k;
            if !odd && fk >= -d && fk <= d && get(vf, fk) >= 0 && get(vf, fk) + bx >= n {
                return Some((
                    (n - bx) as usize,
                    (m - by) as usize,
                    (n - bx0) as usize,
                    (m - by0) as usize,
                ));
            }
        }
    }
    None
}

/// Merge a per-character op stream into contiguous runs.
fn coalesce(ops: Vec<(RunOp, char)>) -> Vec<TextRun> {
    let mut runs: Vec<TextRun> = Vec::new();
    for (op, ch) in ops {
        match runs.last_mut() {
            Some(run) if run.op == op => run.text.push(ch),
            _ => runs.push(TextRun {
                op,
                text: ch.to_string(),
            }),
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(steps: &[Step<'_, &str>]) -> String {
        steps
            .iter()
            .map(|step| match step {
                Step::Both(k) => format!("={k}"),
                Step::OldOnly(k) => format!("-{k}"),
                Step::NewOnly(k) => format!("+{k}"),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    tilo_test_env::scenario! {
        fn an_alignment_keeps_what_both_sides_share;

        phase a_local_edit_aligns_everything_else;
        {
            let old = ["a", "b", "c", "d", "e"];
            let new = ["a", "b", "x", "d", "e"];
            assert_eq!(render(&align(&old, &new)), "=a =b -c +x =d =e");
            let new = ["a", "d", "b", "c", "e"];
            assert_eq!(render(&align(&old, &new)), "=a +d =b =c -d =e");
        }

        phase disjoint_and_empty_sides;
        {
            let none: [&str; 0] = [];
            assert_eq!(render(&align(&["a", "b"], &none)), "-a -b");
            assert_eq!(render(&align(&none, &["a"])), "+a");
            assert_eq!(render(&align(&["a"], &["b"])), "-a +b");
        }

        phase alignment_keeps_a_longest_common_order_on_large_inputs;
        {
            let old: Vec<String> = (0..20_000).map(|n| format!("id{n}")).collect();
            let mut new = old.clone();
            new.remove(5_000);
            new.insert(15_000, "fresh".into());
            let moved = new.remove(100);
            new.push(moved);
            let steps = align(&old, &new);
            let both = steps.iter().filter(|s| matches!(s, Step::Both(_))).count();
            assert_eq!(both, 20_000 - 2);
            let added = steps
                .iter()
                .filter(|s| matches!(s, Step::NewOnly(_)))
                .count();
            assert_eq!(added, 2);
        }

        phase text_runs_keep_the_common_start_and_end;
        {
            let runs = text_runs("the quick fox", "the quick brown fox");
            assert_eq!(
                runs,
                [
                    TextRun {
                        op: RunOp::Equal,
                        text: "the quick ".into()
                    },
                    TextRun {
                        op: RunOp::Insert,
                        text: "brown ".into()
                    },
                    TextRun {
                        op: RunOp::Equal,
                        text: "fox".into()
                    },
                ]
            );
            assert!(text_runs("", "").is_empty());
            assert_eq!(
                text_runs("ab", "b").first().map(|r| r.op),
                Some(RunOp::Delete)
            );
        }
    }
}
