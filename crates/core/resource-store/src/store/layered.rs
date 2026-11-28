//! A map a store holds by key that a staged copy of the store shares rather than copies.
//!
//! A write is drafted and judged in a copy of the store ([`super::Store::stage`]), and a
//! workspace's store holds a document for every few records it keeps. Copying every entry for
//! each write would cost every record the workspace holds: the copy instead reads the store's
//! entries in place and keeps only the ones it changes beside them.

use std::collections::HashMap;
use std::sync::Arc;

/// Values by name: the store's own, or a staged copy's changes over the store's.
pub(crate) struct Layered<V> {
    /// The store's entries, shared with the copies staged from it while they last.
    under: Arc<HashMap<String, V>>,
    /// What a staged copy changed: a value it wrote, or `None` for one it took away. Always
    /// empty in the store itself, which writes into `under`.
    over: HashMap<String, Option<V>>,
    /// Whether this is a staged copy, which leaves `under` as the store holds it.
    staged: bool,
}

impl<V> Default for Layered<V> {
    fn default() -> Self {
        Self {
            under: Arc::default(),
            over: HashMap::new(),
            staged: false,
        }
    }
}

impl<V: Clone> Layered<V> {
    /// A copy to stage writes in: it reads these entries and keeps what it changes apart.
    pub(crate) fn staged(&self) -> Self {
        let under = if self.over.is_empty() {
            Arc::clone(&self.under)
        } else {
            // A copy staged from a staged copy reads what that one changed as its own ground.
            let mut under = (*self.under).clone();
            for (key, value) in &self.over {
                match value {
                    Some(value) => under.insert(key.clone(), value.clone()),
                    None => under.remove(key),
                };
            }
            Arc::new(under)
        };
        Self {
            under,
            over: HashMap::new(),
            staged: true,
        }
    }

    /// The value under `key`.
    pub(crate) fn get(&self, key: &str) -> Option<&V> {
        match self.over.get(key) {
            Some(value) => value.as_ref(),
            None => self.under.get(key),
        }
    }

    /// Whether a value is under `key`.
    pub(crate) fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// The value under `key`, to change.
    pub(crate) fn get_mut(&mut self, key: &str) -> Option<&mut V> {
        if !self.staged {
            return Arc::make_mut(&mut self.under).get_mut(key);
        }
        if !self.over.contains_key(key) {
            let value = self.under.get(key)?.clone();
            self.over.insert(key.to_owned(), Some(value));
        }
        self.over.get_mut(key)?.as_mut()
    }

    /// The value under `key`, to change, put there as `V::default()` when there is none.
    pub(crate) fn entry_or_default(&mut self, key: String) -> &mut V
    where
        V: Default,
    {
        if !self.staged {
            return Arc::make_mut(&mut self.under).entry(key).or_default();
        }
        let under = &self.under;
        self.over
            .entry(key)
            .or_insert_with_key(|key| under.get(key).cloned())
            .get_or_insert_with(V::default)
    }

    /// Put `value` under `key`.
    pub(crate) fn insert(&mut self, key: String, value: V) {
        if self.staged {
            self.over.insert(key, Some(value));
        } else {
            Arc::make_mut(&mut self.under).insert(key, value);
        }
    }

    /// Take away the value under `key`, answering it.
    pub(crate) fn remove(&mut self, key: &str) -> Option<V> {
        if !self.staged {
            return Arc::make_mut(&mut self.under).remove(key);
        }
        let was = self.get(key).cloned();
        self.over.insert(key.to_owned(), None);
        was
    }

    /// Every name a value is under.
    pub(crate) fn keys(&self) -> impl Iterator<Item = &String> {
        self.under
            .keys()
            .filter(|key| !self.over.contains_key(*key))
            .chain(
                self.over
                    .iter()
                    .filter_map(|(key, value)| value.as_ref().map(|_| key)),
            )
    }

    /// How many values there are.
    pub(crate) fn len(&self) -> usize {
        self.keys().count()
    }
}

impl<V> FromIterator<(String, V)> for Layered<V> {
    fn from_iter<I: IntoIterator<Item = (String, V)>>(entries: I) -> Self {
        Self {
            under: Arc::new(entries.into_iter().collect()),
            over: HashMap::new(),
            staged: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A staged copy reads the store's entries and its own changes over them, and the store
    /// keeps its entries as they were.
    #[test]
    fn a_staged_copy_changes_only_itself() {
        let mut held: Layered<u32> = [("a".to_owned(), 1), ("b".to_owned(), 2)]
            .into_iter()
            .collect();
        let mut staged = held.staged();
        *staged.get_mut("a").unwrap() = 10;
        staged.insert("c".to_owned(), 3);
        assert_eq!(staged.remove("b"), Some(2));
        *staged.entry_or_default("d".to_owned()) += 4;
        let mut keys: Vec<&String> = staged.keys().collect();
        keys.sort();
        assert_eq!(keys, ["a", "c", "d"]);
        assert_eq!(staged.len(), 3);
        assert_eq!(staged.get("a"), Some(&10));
        assert!(!staged.contains_key("b"));
        // A copy staged from the staged one reads what it changed.
        let again = staged.staged();
        assert_eq!(again.get("a"), Some(&10));
        assert!(!again.contains_key("b"));
        drop((staged, again));
        assert_eq!(held.get("a"), Some(&1));
        assert_eq!(held.get("b"), Some(&2));
        assert_eq!(held.len(), 2);
        // The store writes in place once no copy shares its entries.
        held.insert("c".to_owned(), 3);
        *held.get_mut("a").unwrap() += 1;
        assert_eq!(held.remove("b"), Some(2));
        assert_eq!(held.get("a"), Some(&2));
        assert_eq!(held.len(), 2);
    }
}
