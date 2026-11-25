//! Values a field holds and an action takes, and the order keys children sort by.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::id::{Hash, MemberId, ResourceId};

/// A value. Totally ordered, so sets of values and grants on values are deterministic.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Debug, Default)]
pub enum Value {
    #[default]
    Null,
    Bool(bool),
    Int(i64),
    Text(String),
    Bytes(Vec<u8>),
    Id(ResourceId),
    Member(MemberId),
    Blob(BlobRef),
    List(Vec<Value>),
    Map(BTreeMap<String, Value>),
}

impl Value {
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_id(&self) -> Option<ResourceId> {
        match self {
            Self::Id(id) => Some(*id),
            _ => None,
        }
    }

    pub fn as_member(&self) -> Option<MemberId> {
        match self {
            Self::Member(member) => Some(*member),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }

    /// The entry of a map value.
    pub fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Map(map) => map.get(key),
            _ => None,
        }
    }

    /// A map value from pairs.
    pub fn map<const N: usize>(pairs: [(&str, Self); N]) -> Self {
        Self::Map(pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
    }
}

impl From<&str> for Value {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<i64> for Value {
    fn from(n: i64) -> Self {
        Self::Int(n)
    }
}

impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Self::Bool(b)
    }
}

impl From<ResourceId> for Value {
    fn from(id: ResourceId) -> Self {
        Self::Id(id)
    }
}

/// Content-addressed bytes a field names. The bytes never enter the log; any device that
/// has them serves them by verified range.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Debug)]
pub struct BlobRef {
    pub hash: Hash,
    pub len: u64,
}

/// Where a child sorts among its siblings: a byte string, compared bytewise. A key can
/// always be made between any two, so inserting never renumbers siblings.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Debug, Default)]
pub struct OrderKey(pub Vec<u8>);

impl OrderKey {
    /// A key after `before` and before `after` (either may be absent). `None` when
    /// `before` is not less than `after`.
    pub fn between(before: Option<&Self>, after: Option<&Self>) -> Option<Self> {
        let low: &[u8] = before.map_or(&[], |k| k.0.as_slice());
        let Some(high) = after else {
            return Some(Self::after(low));
        };
        if low >= high.0.as_slice() {
            return None;
        }
        let mut key = Vec::new();
        let mut i = 0_usize;
        loop {
            let lo = low.get(i).copied().map_or(0_u16, u16::from);
            // Once the key is below `after`'s prefix, this digit has no upper bound.
            let hi = if key.as_slice() == high.0.get(..i).unwrap_or(&[]) {
                high.0.get(i).copied().map_or(0, u16::from)
            } else {
                256
            };
            let mid = lo.saturating_add(hi) / 2;
            if mid > lo {
                key.push(u8::try_from(mid).unwrap_or(u8::MAX));
                return Some(Self(key));
            }
            key.push(u8::try_from(lo).unwrap_or(u8::MAX));
            i = i.saturating_add(1);
            if i > low.len().saturating_add(high.0.len()).saturating_add(2) {
                return None;
            }
        }
    }

    /// The shortest key after `low` that keeps later appends short: the first digit below
    /// 255 goes up by one, and the rest is dropped.
    fn after(low: &[u8]) -> Self {
        for (i, digit) in low.iter().enumerate() {
            if *digit < u8::MAX {
                let mut key = low.get(..i).unwrap_or(&[]).to_vec();
                key.push(digit.saturating_add(1).max(1));
                return Self(key);
            }
        }
        let mut key = low.to_vec();
        key.push(if low.is_empty() { 128 } else { 1 });
        Self(key)
    }

    /// Whether a key could have been made by [`Self::between`]: not empty and not ending
    /// in zero, so another key always fits before it.
    pub fn is_valid(&self) -> bool {
        self.0.last().is_some_and(|last| *last != 0)
    }

    /// `n` keys in order after `before`, for appending many children at once.
    pub fn after_n(before: Option<&Self>, n: usize) -> Vec<Self> {
        let mut out = Vec::with_capacity(n);
        let mut last = before.cloned();
        for _ in 0..n {
            let next = Self::between(last.as_ref(), None).unwrap_or_default();
            last = Some(next.clone());
            out.push(next);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_sort_between_their_neighbours() {
        let a = OrderKey::between(None, None).unwrap();
        let c = OrderKey::between(Some(&a), None).unwrap();
        let b = OrderKey::between(Some(&a), Some(&c)).unwrap();
        assert!(a < b && b < c, "{a:?} {b:?} {c:?}");
        let mut lo = a.clone();
        for _ in 0..200 {
            let k = OrderKey::between(Some(&lo), Some(&b)).unwrap();
            assert!(lo < k && k < b);
            lo = k;
        }
        let first = OrderKey::between(None, Some(&a)).unwrap();
        assert!(first < a);
        assert!(OrderKey::between(Some(&c), Some(&a)).is_none());
    }

    #[test]
    fn appended_keys_stay_short() {
        let keys = OrderKey::after_n(None, 10_000);
        assert!(keys.windows(2).all(|w| w[0] < w[1]));
        assert!(keys.last().unwrap().0.len() < 64);
    }
}
