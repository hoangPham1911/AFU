use std::{
    collections::HashSet,
    hash::Hash,
    sync::{Arc, Mutex},
};

/// In-process set of keys currently being processed. Replaces database row
/// locks held across slow network calls: the claim lives only in memory, so no
/// pooled connection is kept busy while a model or OCR service responds.
pub(crate) struct Claims<K>(Arc<Mutex<HashSet<K>>>);

impl<K> Clone for Claims<K> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<K> Default for Claims<K> {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(HashSet::new())))
    }
}

impl<K: Eq + Hash + Clone> Claims<K> {
    /// Returns `None` when the key is already claimed.
    pub(crate) fn claim(&self, key: K) -> Option<Claim<K>> {
        let mut keys = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        keys.insert(key.clone()).then(|| Claim {
            keys: self.0.clone(),
            key,
        })
    }
}

pub(crate) struct Claim<K: Eq + Hash> {
    keys: Arc<Mutex<HashSet<K>>>,
    key: K,
}

impl<K: Eq + Hash> Drop for Claim<K> {
    fn drop(&mut self) {
        let mut keys = self
            .keys
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        keys.remove(&self.key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claim_is_exclusive_until_dropped() {
        let claims = Claims::default();
        let first = claims.claim(1);
        assert!(first.is_some());
        assert!(claims.claim(1).is_none());
        assert!(claims.claim(2).is_some());
        drop(first);
        assert!(claims.claim(1).is_some());
    }
}
