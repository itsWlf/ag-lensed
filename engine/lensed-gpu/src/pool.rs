// The scratch pool: textures a stage writes in full before it reads them and needs only while it is encoded (the lens blur scratch, the glare layer, the bloom source and tail), lent by size, format, and usage.
// A stage takes a texture, encodes its use, and gives it back, so the next stage of the same frame may take the same texture: the queue runs the work in the order it was encoded.
// Free textures are kept between frames up to a byte cap (budget::Cuts::pool_bytes), newest first, so a drag does not make and free textures every frame; an idle trim releases them all.

// What the pool lends: a value with a key that says which requests it serves, and its bytes.
pub trait Pooled: Clone + PartialEq {
    type Key: PartialEq + Clone + std::fmt::Debug;
    fn key(&self) -> Self::Key;
    fn bytes(&self) -> u64;
}

impl Pooled for wgpu::Texture {
    type Key = ([u32; 2], wgpu::TextureFormat, wgpu::TextureUsages);
    fn key(&self) -> Self::Key {
        ([self.width(), self.height()], self.format(), self.usage())
    }
    fn bytes(&self) -> u64 {
        crate::gpu::texture_bytes(self)
    }
}

// Lent and free values; free ones carry the count of gives when they came back.
pub struct Pool<T: Pooled> {
    free: Vec<(T, u64)>,
    lent: Vec<T>,
    gives: u64,
    // Values made because no free one fit, since the pool was made.
    pub made: u64,
}

impl<T: Pooled> Default for Pool<T> {
    fn default() -> Self {
        Pool { free: Vec::new(), lent: Vec::new(), gives: 0, made: 0 }
    }
}

impl<T: Pooled> Pool<T> {
    // A free value of `key`, the one given back last, or a new one from `make`; the value is lent until it is given back.
    pub fn take(&mut self, key: &T::Key, make: impl FnOnce() -> T) -> T {
        let found = self.free.iter().enumerate().filter(|(_, (t, _))| t.key() == *key).max_by_key(|(_, (_, stamp))| *stamp).map(|(i, _)| i);
        let t = match found {
            Some(i) => self.free.swap_remove(i).0,
            None => {
                self.made += 1;
                make()
            }
        };
        debug_assert!(!self.lent.contains(&t), "the pool lent a value that is lent");
        self.lent.push(t.clone());
        t
    }

    // Takes a value back; a value the pool did not lend is ignored.
    pub fn give(&mut self, t: T) {
        if let Some(i) = self.lent.iter().position(|l| *l == t) {
            self.lent.swap_remove(i);
            self.gives += 1;
            self.free.push((t, self.gives));
        }
    }

    // Releases free values beyond `keep` bytes, the ones given back longest ago first, through `release`.
    pub fn trim(&mut self, keep: u64, mut release: impl FnMut(T)) {
        self.free.sort_by_key(|e| std::cmp::Reverse(e.1));
        let mut held = 0u64;
        let mut kept = Vec::new();
        for (t, stamp) in self.free.drain(..) {
            if held + t.bytes() <= keep {
                held += t.bytes();
                kept.push((t, stamp));
            } else {
                release(t);
            }
        }
        self.free = kept;
    }

    pub fn free_bytes(&self) -> u64 {
        self.free.iter().map(|(t, _)| t.bytes()).sum()
    }

    pub fn lent_bytes(&self) -> u64 {
        self.lent.iter().map(|t| t.bytes()).sum()
    }

    pub fn lent_count(&self) -> usize {
        self.lent.len()
    }

    pub fn free_count(&self) -> usize {
        self.free.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, PartialEq)]
    struct Fake {
        id: u32,
        key: u32,
        bytes: u64,
    }

    impl Pooled for Fake {
        type Key = u32;
        fn key(&self) -> u32 {
            self.key
        }
        fn bytes(&self) -> u64 {
            self.bytes
        }
    }

    fn maker(next: &mut u32, key: u32, bytes: u64) -> impl FnOnce() -> Fake + '_ {
        move || {
            *next += 1;
            Fake { id: *next, key, bytes }
        }
    }

    #[test]
    fn a_value_is_never_lent_to_two_users_at_once() {
        let mut pool = Pool::default();
        let mut next = 0;
        let a = pool.take(&1, maker(&mut next, 1, 10));
        let b = pool.take(&1, maker(&mut next, 1, 10));
        assert_ne!(a, b);
        pool.give(a.clone());
        let c = pool.take(&1, maker(&mut next, 1, 10));
        assert_eq!(c, a);
        let d = pool.take(&1, maker(&mut next, 1, 10));
        assert!(d != b && d != c);
        assert_eq!(pool.made, 3);
        assert_eq!(pool.lent_count(), 3);
    }

    #[test]
    fn a_value_serves_only_its_own_key() {
        let mut pool = Pool::default();
        let mut next = 0;
        let a = pool.take(&1, maker(&mut next, 1, 10));
        pool.give(a.clone());
        let b = pool.take(&2, maker(&mut next, 2, 10));
        assert_ne!(a, b);
        assert_eq!(pool.free_count(), 1);
    }

    #[test]
    fn a_trim_keeps_the_newest_free_values_under_the_cap() {
        let mut pool = Pool::default();
        let mut next = 0;
        let v: Vec<Fake> = (0..4).map(|_| pool.take(&1, maker(&mut next, 1, 10))).collect();
        for t in &v {
            pool.give(t.clone());
        }
        let mut released = Vec::new();
        pool.trim(25, |t| released.push(t.id));
        assert_eq!(pool.free_bytes(), 20);
        assert_eq!(released, vec![2, 1]);
        pool.trim(0, |t| released.push(t.id));
        assert_eq!(pool.free_count(), 0);
        assert_eq!(released.len(), 4);
    }

    #[test]
    fn a_value_given_twice_comes_back_once() {
        let mut pool = Pool::default();
        let mut next = 0;
        let a = pool.take(&1, maker(&mut next, 1, 10));
        pool.give(a.clone());
        pool.give(a.clone());
        assert_eq!(pool.free_count(), 1);
        let b = pool.take(&1, maker(&mut next, 1, 10));
        let c = pool.take(&1, maker(&mut next, 1, 10));
        assert_ne!(b, c);
    }
}
