//! Bounded, lock-recovering expiring map over a caller-supplied monotonic instant `I`.

use std::collections::BTreeMap;
use std::ops::Add;
use std::sync::Mutex;
use std::time::Duration;

use crate::MutexRecover;

#[derive(Debug)]
pub struct TtlMap<K, V, I> {
    ttl: Duration,
    max_entries: usize,
    entries: Mutex<BTreeMap<K, (V, I)>>,
}

pub type TtlSet<K, I> = TtlMap<K, (), I>;

fn prune<K: Ord, V, I: Copy + Ord>(entries: &mut BTreeMap<K, (V, I)>, now: I) {
    entries.retain(|_, (_, exp)| *exp > now);
}

fn evict_if_full<K: Ord, V, I: Copy + Ord>(entries: &mut BTreeMap<K, (V, I)>, max: usize) {
    if max == 0 {
        return;
    }
    while entries.len() >= max {
        let Some(oldest) = entries
            .values()
            .enumerate()
            .min_by_key(|(_, (_, exp))| *exp)
            .map(|(i, _)| i)
        else {
            break;
        };
        let mut idx = 0_usize;
        entries.retain(|_, _| {
            let keep = idx != oldest;
            idx = idx.saturating_add(1);
            keep
        });
    }
}

impl<K: Ord, V, I: Copy + Ord> TtlMap<K, V, I> {
    #[must_use]
    pub const fn new(ttl: Duration, max_entries: usize) -> Self {
        Self {
            ttl,
            max_entries,
            entries: Mutex::new(BTreeMap::new()),
        }
    }

    pub fn insert_until(&self, key: K, value: V, expires_at: I, now: I) {
        let mut entries = self.entries.lock_recover();
        prune(&mut entries, now);
        if expires_at <= now {
            entries.remove(&key);
            return;
        }
        if !entries.contains_key(&key) {
            evict_if_full(&mut entries, self.max_entries);
        }
        entries.insert(key, (value, expires_at));
    }

    pub fn get_at(&self, key: &K, now: I) -> Option<V>
    where
        V: Clone,
    {
        let mut entries = self.entries.lock_recover();
        if let Some((v, exp)) = entries.get(key) {
            if *exp > now {
                return Some(v.clone());
            }
            entries.remove(key);
        }
        None
    }

    pub fn contains_at(&self, key: &K, now: I) -> bool {
        let mut entries = self.entries.lock_recover();
        if let Some((_, exp)) = entries.get(key) {
            if *exp > now {
                return true;
            }
            entries.remove(key);
        }
        false
    }

    pub fn take_at(&self, key: &K, now: I) -> Option<V> {
        let (v, exp) = self.entries.lock_recover().remove(key)?;
        (exp > now).then_some(v)
    }

    pub fn remove(&self, key: &K) -> Option<V> {
        self.entries.lock_recover().remove(key).map(|(v, _)| v)
    }

    pub fn clear(&self) {
        self.entries.lock_recover().clear();
    }

    pub fn len_at(&self, now: I) -> usize {
        let mut entries = self.entries.lock_recover();
        prune(&mut entries, now);
        entries.len()
    }

    pub fn is_empty_at(&self, now: I) -> bool {
        self.len_at(now) == 0
    }

    pub fn retain_at(&self, now: I, mut f: impl FnMut(&K, &mut V) -> bool) {
        self.entries
            .lock_recover()
            .retain(|k, (v, exp)| *exp > now && f(k, v));
    }

    pub fn take_first_at(&self, now: I, mut pred: impl FnMut(&K, &V) -> bool) -> Option<(K, V)> {
        let mut entries = self.entries.lock_recover();
        prune(&mut entries, now);
        entries
            .extract_if(.., |k, (v, _)| pred(k, v))
            .next()
            .map(|(k, (v, _))| (k, v))
    }

    pub fn release_if(&self, key: &K, token: I) -> bool {
        let mut entries = self.entries.lock_recover();
        if entries.get(key).is_some_and(|(_, exp)| *exp == token) {
            entries.remove(key);
            true
        } else {
            false
        }
    }
}

impl<K: Ord, V, I: Copy + Ord + Add<Duration, Output = I>> TtlMap<K, V, I> {
    pub fn insert_at(&self, key: K, value: V, now: I) {
        self.insert_until(key, value, Add::add(now, self.ttl), now);
    }

    pub fn try_claim_at(&self, key: K, value: V, now: I) -> Option<I> {
        let exp = Add::add(now, self.ttl);
        if exp <= now {
            return None;
        }
        {
            let mut entries = self.entries.lock_recover();
            prune(&mut entries, now);
            if entries.contains_key(&key) {
                return None;
            }
            evict_if_full(&mut entries, self.max_entries);
            entries.insert(key, (value, exp));
        }
        Some(exp)
    }
}

#[derive(Debug)]
pub struct ClaimGuard<'a, K: Ord, V, I: Copy + Ord> {
    map: &'a TtlMap<K, V, I>,
    key: K,
    token: I,
    armed: bool,
}

impl<'a, K: Ord, V, I: Copy + Ord> ClaimGuard<'a, K, V, I> {
    #[must_use]
    pub fn new(map: &'a TtlMap<K, V, I>, key: K, token: I) -> Self {
        Self {
            map,
            key,
            token,
            armed: true,
        }
    }

    pub fn disarm(&mut self) {
        self.armed = false;
    }
}

impl<K: Ord, V, I: Copy + Ord> Drop for ClaimGuard<'_, K, V, I> {
    fn drop(&mut self) {
        if self.armed {
            let _ = self.map.release_if(&self.key, self.token);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
    struct Tick(u64);
    impl Add<Duration> for Tick {
        type Output = Self;
        fn add(self, rhs: Duration) -> Self {
            Self(
                self.0
                    .saturating_add(u64::try_from(rhs.as_millis()).unwrap_or(u64::MAX)),
            )
        }
    }

    #[test]
    fn expiry_eviction_filter_and_claims() {
        let m: TtlMap<&str, u32, Tick> = TtlMap::new(Duration::from_secs(10), 3);
        m.insert_until("mid", 2, Tick(20_000), Tick(0));
        m.insert_until("old", 1, Tick(10_000), Tick(0));
        m.insert_until("new", 3, Tick(30_000), Tick(0));
        m.insert_until("mid", 22, Tick(25_000), Tick(1_000)); // update does not evict
        assert_eq!(
            (m.len_at(Tick(1_000)), m.get_at(&"old", Tick(1_000))),
            (3, Some(1))
        );
        m.insert_until("4th", 4, Tick(40_000), Tick(1_000)); // evicts oldest
        assert_eq!(m.get_at(&"old", Tick(1_000)), None);
        assert_eq!(
            m.take_first_at(Tick(25_000), |_, &v| v >= 3),
            Some(("4th", 4))
        );
        m.retain_at(Tick(25_000), |_, v| *v == 3);
        assert_eq!(
            (m.len_at(Tick(25_000)), m.take_at(&"new", Tick(30_000))),
            (1, None)
        );
        assert!(m.is_empty_at(Tick(30_000)));

        let set: TtlSet<&str, Tick> = TtlMap::new(Duration::from_secs(30), 8);
        let t1 = set.try_claim_at("k1", (), Tick(1_000)).unwrap();
        assert_eq!(set.try_claim_at("k1", (), Tick(15_000)), None);
        drop(ClaimGuard::new(&set, "k1", t1));
        assert!(!set.contains_at(&"k1", Tick(15_000)));
        let t2 = set.try_claim_at("k2", (), Tick(1_000)).unwrap();
        let mut g = ClaimGuard::new(&set, "k2", t2);
        g.disarm();
        drop(g);
        assert!(set.contains_at(&"k2", Tick(15_000)));
        assert!(!set.contains_at(&"k2", Tick(35_000)));
        let stale = ClaimGuard::new(&set, "k3", set.try_claim_at("k3", (), Tick(1_000)).unwrap());
        let fresh = set.try_claim_at("k3", (), Tick(35_000)).unwrap();
        drop(stale);
        assert!(set.contains_at(&"k3", Tick(35_000)) && set.release_if(&"k3", fresh));
    }
}
