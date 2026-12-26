//! A hash map implementation for `no_std`.
//!
//! Uses open addressing with linear probing and tombstone deletion. The
//! default hasher is a non-cryptographic FNV-1a 64-bit hash. The API mirrors
//! the subset of [`std::collections::HashMap`](https://doc.rust-lang.org/std/collections/struct.HashMap.html)
//! that does not require `std`.

use core::borrow::Borrow;
use core::fmt;
use core::hash::{BuildHasher, Hash, Hasher};
use core::iter::FusedIterator;

use alloc::vec::Vec;

const FNV_OFFSET: u64 = 0xcbf29ce484222325;
const FNV_PRIME: u64 = 0x100000001b3;

/// The default hasher for [`HashMap`], implementing the FNV-1a hash.
#[derive(Default, Clone)]
pub struct FnvHasher {
    hash: u64,
}

impl FnvHasher {
    /// Creates a new hasher with the FNV-1a offset basis.
    #[inline]
    pub const fn new() -> Self {
        Self { hash: FNV_OFFSET }
    }
}

impl Hasher for FnvHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.hash
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.hash ^= byte as u64;
            self.hash = self.hash.wrapping_mul(FNV_PRIME);
        }
    }
}

/// A builder for the default [`FnvHasher`].
///
/// This is the type parameter default of [`HashMap`], mirroring
/// `std::collections::RandomState` in purpose. Unlike the one in `std`, it is
/// deterministic, which is acceptable as the hash function is not
/// cryptographic.
#[derive(Default, Clone)]
pub struct RandomState;

impl BuildHasher for RandomState {
    type Hasher = FnvHasher;

    #[inline]
    fn build_hasher(&self) -> FnvHasher {
        FnvHasher::new()
    }
}

#[derive(Clone)]
enum Bucket<K, V> {
    Empty,
    Deleted,
    Full(K, V),
}

/// A hash map implemented with open addressing and linear probing.
///
/// See [`std::collections::HashMap`](https://doc.rust-lang.org/std/collections/struct.HashMap.html)
/// for the corresponding type in the standard library.
pub struct HashMap<K, V, S = RandomState> {
    buckets: Vec<Bucket<K, V>>,
    len: usize,
    deleted: usize,
    hash_builder: S,
}

const MIN_CAPACITY: usize = 8;
const EMPTY_SLOT: usize = usize::MAX;

impl<K, V, S> Default for HashMap<K, V, S>
where
    S: BuildHasher + Default,
{
    fn default() -> Self {
        Self {
            buckets: Vec::new(),
            len: 0,
            deleted: 0,
            hash_builder: S::default(),
        }
    }
}

impl<K, V> HashMap<K, V, RandomState> {
    /// Creates an empty `HashMap` with the default hasher.
    pub fn new() -> Self {
        Self {
            buckets: Vec::new(),
            len: 0,
            deleted: 0,
            hash_builder: RandomState,
        }
    }
}

impl<K: Hash + Eq, V, S: BuildHasher> HashMap<K, V, S> {
    #[inline]
    fn hash_of<Q: ?Sized + Hash>(&self, key: &Q) -> u64 {
        let mut hasher = self.hash_builder.build_hasher();
        key.hash(&mut hasher);
        hasher.finish()
    }

    /// Ensures there is room for one more entry, rehashing if necessary.
    fn reserve_one(&mut self) {
        if self.buckets.is_empty() {
            self.rehash(MIN_CAPACITY);
            return;
        }
        let cap = self.buckets.len();
        let used = self.len + self.deleted;
        if (used + 1) * 4 > cap * 3 {
            // Rehashing discards tombstones, so size for live entries only.
            let new_cap = MIN_CAPACITY.max((self.len + 1).next_power_of_two() * 2);
            self.rehash(new_cap);
        }
    }

    /// Rebuilds the table with the given capacity (must be a power of two).
    fn rehash(&mut self, new_cap: usize) {
        debug_assert!(new_cap.is_power_of_two());
        let mask = new_cap - 1;
        let mut new_buckets: Vec<Bucket<K, V>> = Vec::with_capacity(new_cap);
        new_buckets.resize_with(new_cap, || Bucket::Empty);
        let old = core::mem::replace(&mut self.buckets, new_buckets);
        self.deleted = 0;

        let mut live = 0;
        for bucket in old {
            if let Bucket::Full(key, value) = bucket {
                let hash = self.hash_of(&key);
                let mut idx = (hash as usize) & mask;
                while !matches!(self.buckets[idx], Bucket::Empty) {
                    idx = (idx + 1) & mask;
                }
                self.buckets[idx] = Bucket::Full(key, value);
                live += 1;
            }
        }
        self.len = live;
    }

    /// Finds the slot of `key`, or `None` if the probing sequence hit an empty
    /// slot (meaning the key is absent).
    fn find_slot<Q: ?Sized>(&self, key: &Q) -> Option<usize>
    where
        K: Borrow<Q>,
        Q: Hash + Eq,
    {
        if self.buckets.is_empty() {
            return None;
        }
        let hash = self.hash_of(key);
        let mask = self.buckets.len() - 1;
        let mut idx = (hash as usize) & mask;
        loop {
            match &self.buckets[idx] {
                Bucket::Empty => return None,
                Bucket::Deleted => {}
                Bucket::Full(k, _) => {
                    if k.borrow() == key {
                        return Some(idx);
                    }
                }
            }
            idx = (idx + 1) & mask;
        }
    }

    /// Returns the number of entries in the map.
    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    /// Returns `true` if the map contains no entries.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Inserts a key-value pair, returning the old value if the key was
    /// already present.
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        self.reserve_one();
        let hash = self.hash_of(&key);
        let mask = self.buckets.len() - 1;
        let mut idx = (hash as usize) & mask;
        let mut first_deleted = EMPTY_SLOT;
        let existing = loop {
            match &self.buckets[idx] {
                Bucket::Empty => break None,
                Bucket::Deleted => {
                    if first_deleted == EMPTY_SLOT {
                        first_deleted = idx;
                    }
                }
                Bucket::Full(k, _) => {
                    if *k == key {
                        break Some(idx);
                    }
                }
            }
            idx = (idx + 1) & mask;
        };
        if let Some(slot) = existing {
            let old = core::mem::replace(
                &mut self.buckets[slot],
                Bucket::Full(key, value),
            );
            return match old {
                Bucket::Full(_, v) => Some(v),
                _ => unreachable!(),
            };
        }
        let slot = if first_deleted != EMPTY_SLOT {
            first_deleted
        } else {
            idx
        };
        self.buckets[slot] = Bucket::Full(key, value);
        self.len += 1;
        None
    }

    /// Returns a reference to the value corresponding to the key.
    pub fn get<Q: ?Sized>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq,
    {
        let slot = self.find_slot(key)?;
        match &self.buckets[slot] {
            Bucket::Full(_, v) => Some(v),
            _ => None,
        }
    }

    /// Returns a mutable reference to the value corresponding to the key.
    pub fn get_mut<Q: ?Sized>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq,
    {
        let slot = self.find_slot(key)?;
        match &mut self.buckets[slot] {
            Bucket::Full(_, v) => Some(v),
            _ => None,
        }
    }

    /// Returns `true` if the map contains the key.
    pub fn contains_key<Q: ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Hash + Eq,
    {
        self.find_slot(key).is_some()
    }

    /// Removes a key from the map, returning its value if it was present.
    pub fn remove<Q: ?Sized>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq,
    {
        let slot = self.find_slot(key)?;
        let old = core::mem::replace(&mut self.buckets[slot], Bucket::Deleted);
        self.len -= 1;
        self.deleted += 1;
        // `find_slot` only returns slots marked `Full`.
        match old {
            Bucket::Full(_, v) => Some(v),
            _ => unreachable!(),
        }
    }

    /// Clears the map, keeping the allocated capacity.
    pub fn clear(&mut self) {
        for bucket in self.buckets.iter_mut() {
            *bucket = Bucket::Empty;
        }
        self.len = 0;
        self.deleted = 0;
    }

    /// Iterates over the key-value pairs in an arbitrary order.
    pub fn iter(&self) -> Iter<'_, K, V> {
        Iter {
            inner: self.buckets.iter(),
        }
    }

    /// Mutably iterates over the key-value pairs in an arbitrary order.
    pub fn iter_mut(&mut self) -> IterMut<'_, K, V> {
        IterMut {
            inner: self.buckets.iter_mut(),
        }
    }
}

impl<K, V, S> fmt::Debug for HashMap<K, V, S>
where
    K: fmt::Debug + Hash + Eq,
    V: fmt::Debug,
    S: BuildHasher,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl<K: Clone, V: Clone, S: Clone> Clone for HashMap<K, V, S> {
    fn clone(&self) -> Self {
        Self {
            buckets: self.buckets.clone(),
            len: self.len,
            deleted: self.deleted,
            hash_builder: self.hash_builder.clone(),
        }
    }
}

impl<K: Hash + Eq, V, S: BuildHasher + Default> FromIterator<(K, V)> for HashMap<K, V, S> {
    fn from_iter<T: IntoIterator<Item = (K, V)>>(iter: T) -> Self {
        let mut map = Self::default();
        for (key, value) in iter {
            map.insert(key, value);
        }
        map
    }
}

/// An iterator over the entries of a [`HashMap`].
pub struct Iter<'a, K, V> {
    inner: core::slice::Iter<'a, Bucket<K, V>>,
}

impl<'a, K, V> Iterator for Iter<'a, K, V> {
    type Item = (&'a K, &'a V);

    fn next(&mut self) -> Option<Self::Item> {
        for bucket in self.inner.by_ref() {
            if let Bucket::Full(k, v) = bucket {
                return Some((k, v));
            }
        }
        None
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.inner.len()))
    }
}

impl<K, V> FusedIterator for Iter<'_, K, V> {}

/// A mutable iterator over the entries of a [`HashMap`].
pub struct IterMut<'a, K, V> {
    inner: core::slice::IterMut<'a, Bucket<K, V>>,
}

impl<'a, K, V> Iterator for IterMut<'a, K, V> {
    type Item = (&'a K, &'a mut V);

    fn next(&mut self) -> Option<Self::Item> {
        for bucket in self.inner.by_ref() {
            if let Bucket::Full(k, v) = bucket {
                return Some((k, v));
            }
        }
        None
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.inner.len()))
    }
}

impl<K, V> FusedIterator for IterMut<'_, K, V> {}

/// An owning iterator over the entries of a [`HashMap`].
pub struct IntoIter<K, V> {
    inner: alloc::vec::IntoIter<Bucket<K, V>>,
}

impl<K, V> Iterator for IntoIter<K, V> {
    type Item = (K, V);

    fn next(&mut self) -> Option<Self::Item> {
        for bucket in self.inner.by_ref() {
            if let Bucket::Full(k, v) = bucket {
                return Some((k, v));
            }
        }
        None
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.inner.len()))
    }
}

impl<K, V> FusedIterator for IntoIter<K, V> {}

impl<K, V, S: BuildHasher> IntoIterator for HashMap<K, V, S> {
    type Item = (K, V);
    type IntoIter = IntoIter<K, V>;

    fn into_iter(self) -> Self::IntoIter {
        IntoIter {
            inner: self.buckets.into_iter(),
        }
    }
}

impl<'a, K: Hash + Eq, V, S: BuildHasher> IntoIterator for &'a HashMap<K, V, S> {
    type Item = (&'a K, &'a V);
    type IntoIter = Iter<'a, K, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a, K: Hash + Eq, V, S: BuildHasher> IntoIterator for &'a mut HashMap<K, V, S> {
    type Item = (&'a K, &'a mut V);
    type IntoIter = IterMut<'a, K, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}
