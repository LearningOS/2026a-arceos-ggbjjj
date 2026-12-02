//! Collections backed by the ArceOS allocator.

pub use alloc::collections::*;

use alloc::vec::Vec;
use core::borrow::Borrow;
use core::hash::{Hash, Hasher};

/// A hash map for keys that implement [`Hash`] and [`Eq`].
///
/// The hasher is deterministic and intended for trusted keys.
pub struct HashMap<K, V> {
    slots: Vec<Option<Entry<K, V>>>,
    len: usize,
}

struct Entry<K, V> {
    hash: usize,
    key: K,
    value: V,
}

impl<K, V> HashMap<K, V> {
    /// Creates an empty map.
    pub const fn new() -> Self {
        Self {
            slots: Vec::new(),
            len: 0,
        }
    }

    /// Returns the number of entries.
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Returns true if the map has no entries.
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Visits each key and value in arbitrary order.
    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.slots
            .iter()
            .flatten()
            .map(|entry| (&entry.key, &entry.value))
    }
}

impl<K: Eq + Hash, V> HashMap<K, V> {
    /// Inserts a value and returns the previous value, if present.
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        let hash = hash_key(&key);
        if let Some(index) = self.find(&key, hash) {
            let entry = self.slots[index].as_mut().unwrap();
            return Some(core::mem::replace(&mut entry.value, value));
        }

        if self.len >= self.slots.len() - self.slots.len() / 4 {
            let size = self
                .slots
                .len()
                .checked_mul(2)
                .expect("hash map capacity overflow")
                .max(8);
            let mut slots = Vec::with_capacity(size);
            slots.resize_with(size, || None);
            for entry in core::mem::take(&mut self.slots).into_iter().flatten() {
                Self::place(&mut slots, entry);
            }
            self.slots = slots;
        }

        Self::place(&mut self.slots, Entry { hash, key, value });
        self.len += 1;
        None
    }

    /// Returns the value associated with a key.
    pub fn get<Q: Eq + Hash + ?Sized>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
    {
        let index = self.find(key, hash_key(key))?;
        self.slots[index].as_ref().map(|entry| &entry.value)
    }

    /// Removes a key and returns its value, if present.
    pub fn remove<Q: Eq + Hash + ?Sized>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
    {
        let mut hole = self.find(key, hash_key(key))?;
        let removed = self.slots[hole].take()?;
        let mask = self.slots.len() - 1;
        let mut index = (hole + 1) & mask;
        while let Some(entry) = &self.slots[index] {
            let home = entry.hash & mask;
            // Shift an entry back if its probe sequence crosses the hole.
            if (hole.wrapping_sub(home) & mask) < (index.wrapping_sub(home) & mask) {
                self.slots.swap(hole, index);
                hole = index;
            }
            index = (index + 1) & mask;
        }
        self.len -= 1;
        Some(removed.value)
    }

    fn find<Q: Eq + Hash + ?Sized>(&self, key: &Q, hash: usize) -> Option<usize>
    where
        K: Borrow<Q>,
    {
        let mask = self.slots.len().checked_sub(1)?;
        let mut index = hash & mask;
        while let Some(entry) = &self.slots[index] {
            if entry.hash == hash && entry.key.borrow() == key {
                return Some(index);
            }
            index = (index + 1) & mask;
        }
        None
    }

    fn place(slots: &mut [Option<Entry<K, V>>], entry: Entry<K, V>) {
        let mask = slots.len() - 1;
        let mut index = entry.hash & mask;
        while slots[index].is_some() {
            index = (index + 1) & mask;
        }
        slots[index] = Some(entry);
    }
}

impl<K, V> Default for HashMap<K, V> {
    fn default() -> Self {
        Self::new()
    }
}

fn hash_key(key: &(impl Hash + ?Sized)) -> usize {
    let mut hasher = Fnv1a(0xcbf2_9ce4_8422_2325);
    key.hash(&mut hasher);
    hasher.finish() as usize
}

struct Fnv1a(u64);

impl Hasher for Fnv1a {
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn finish(&self) -> u64 {
        self.0
    }
}
