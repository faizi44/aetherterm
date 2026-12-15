use foldhash::fast::RandomState;
use std::collections::HashMap;
use std::hash::Hash;

/// Fixed-size bit set used to mark live entries.
#[derive(Debug)]
pub struct BitSet(Vec<u64>);

impl BitSet {
    pub fn new(len: usize) -> Self {
        Self(vec![0; len.div_ceil(64)])
    }

    pub fn insert(&mut self, i: usize) {
        if let Some(word) = self.0.get_mut(i / 64) {
            *word |= 1 << (i % 64);
        }
    }

    pub fn contains(&self, i: usize) -> bool {
        self.0.get(i / 64).is_some_and(|w| w >> (i % 64) & 1 == 1)
    }
}

/// Maps values to small stable IDs, up to a fixed number of live values.
#[derive(Debug)]
pub struct Interner<T> {
    ids: HashMap<T, u32, RandomState>,
    items: Vec<Option<T>>,
    free: Vec<u32>,
    max: usize,
}

impl<T: Clone + Eq + Hash> Interner<T> {
    pub fn new(max: usize) -> Self {
        Self { ids: HashMap::default(), items: Vec::new(), free: Vec::new(), max }
    }

    /// Returns the ID for `value`, or `None` when the table is full.
    pub fn intern(&mut self, value: &T) -> Option<u32> {
        if let Some(id) = self.ids.get(value) {
            return Some(*id);
        }
        let id = if let Some(id) = self.free.pop() {
            self.items[id as usize] = Some(value.clone());
            id
        } else if self.items.len() < self.max {
            self.items.push(Some(value.clone()));
            (self.items.len() - 1) as u32
        } else {
            return None;
        };
        self.ids.insert(value.clone(), id);
        Some(id)
    }

    pub fn get(&self, id: u32) -> Option<&T> {
        self.items.get(id as usize)?.as_ref()
    }

    /// Frees every entry whose ID is not in `live`. Surviving IDs stay valid.
    pub fn retain(&mut self, live: &BitSet) {
        for (i, slot) in self.items.iter_mut().enumerate() {
            if !live.contains(i)
                && let Some(value) = slot.take()
            {
                self.ids.remove(&value);
                self.free.push(i as u32);
            }
        }
    }

    /// Few places are left, or none.
    pub fn is_crowded(&self) -> bool {
        self.ids.len() + self.max / 8 >= self.max
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Number of ID slots handed out so far, for sizing a `BitSet`.
    pub fn slots(&self) -> usize {
        self.items.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_and_reusable() {
        let mut t = Interner::new(2);
        let a = t.intern(&"a").unwrap();
        let b = t.intern(&"b").unwrap();
        assert_eq!(t.intern(&"a"), Some(a));
        assert_eq!(t.intern(&"c"), None);
        let mut live = BitSet::new(t.slots());
        live.insert(b as usize);
        t.retain(&live);
        assert_eq!(t.get(a), None);
        assert_eq!(t.get(b), Some(&"b"));
        assert_eq!(t.intern(&"c"), Some(a));
        assert_eq!(t.len(), 2);
    }
}
