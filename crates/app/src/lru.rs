//! A least-recently-used map with a byte budget (M8 memory ceilings): the
//! preview's decoded stills and the timeline thumbnails stay within a fixed
//! amount of memory however large the project is.

use std::collections::HashMap;
use std::hash::Hash;

#[derive(Debug)]
pub(crate) struct ByteLru<K, V> {
    budget: u64,
    bytes: u64,
    tick: u64,
    entries: HashMap<K, (V, u64, u64)>,
}

impl<K: Eq + Hash + Copy, V: Clone> ByteLru<K, V> {
    #[must_use]
    pub(crate) fn new(budget: u64) -> Self {
        ByteLru {
            budget,
            bytes: 0,
            tick: 0,
            entries: HashMap::new(),
        }
    }

    /// The value for `key`, marked as just used.
    pub(crate) fn get(&mut self, key: &K) -> Option<V> {
        self.tick += 1;
        let tick = self.tick;
        self.entries.get_mut(key).map(|(v, _, used)| {
            *used = tick;
            v.clone()
        })
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn contains(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    /// Stores `value` (costing `bytes`), then drops the least recently used
    /// entries until the total fits the budget. The new entry always stays,
    /// even if it alone is larger than the budget.
    pub(crate) fn insert(&mut self, key: K, value: V, bytes: u64) {
        self.tick += 1;
        if let Some((_, old, _)) = self.entries.insert(key, (value, bytes, self.tick)) {
            self.bytes -= old;
        }
        self.bytes += bytes;
        while self.bytes > self.budget && self.entries.len() > 1 {
            let Some(oldest) = self
                .entries
                .iter()
                .filter(|(k, _)| **k != key)
                .min_by_key(|(_, (_, _, used))| *used)
                .map(|(k, _)| *k)
            else {
                break;
            };
            if let Some((_, b, _)) = self.entries.remove(&oldest) {
                self.bytes -= b;
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn remove(&mut self, key: &K) {
        if let Some((_, b, _)) = self.entries.remove(key) {
            self.bytes -= b;
        }
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn bytes(&self) -> u64 {
        self.bytes
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_within_the_budget_dropping_the_least_recently_used() {
        let mut c = ByteLru::new(300);
        c.insert(1, "a", 100);
        c.insert(2, "b", 100);
        c.insert(3, "c", 100);
        assert_eq!(c.get(&1), Some("a"), "1 is now the most recent");
        c.insert(4, "d", 100);
        assert!(!c.contains(&2), "2 was the least recently used");
        assert!(c.contains(&1) && c.contains(&3) && c.contains(&4));
        assert_eq!(c.bytes(), 300);
    }

    #[test]
    fn replacing_an_entry_updates_the_total_and_oversized_entries_stay_alone() {
        let mut c = ByteLru::new(250);
        c.insert(1, "a", 100);
        c.insert(1, "a2", 150);
        assert_eq!(c.bytes(), 150);
        assert_eq!(c.len(), 1);
        c.insert(2, "huge", 1_000);
        assert_eq!(c.len(), 1, "everything else made room");
        assert_eq!(c.get(&2), Some("huge"));
        c.remove(&2);
        assert_eq!((c.len(), c.bytes()), (0, 0));
    }

    #[test]
    fn thousands_of_inserts_never_exceed_the_budget() {
        let mut c = ByteLru::new(10_000);
        for i in 0..5_000u32 {
            c.insert(i, i, 97);
            assert!(c.bytes() <= 10_000);
        }
        assert_eq!(c.len(), 10_000 / 97);
    }
}
