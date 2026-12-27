//! The same numbers for the same seed, whatever the versions of our crates.

/// SplitMix64.
pub struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Self { Random(seed) }

    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// From 0 up to but not including `n`.
    pub fn below(&mut self, n: usize) -> usize { (self.next() % n as u64) as usize }

    /// From `a` up to but not including `b`.
    pub fn between(&mut self, a: i64, b: i64) -> i64 { a + self.below((b - a) as usize) as i64 }

    /// From 0 up to but not including 1.
    pub fn unit(&mut self) -> f64 { (self.next() >> 11) as f64 / (1u64 << 53) as f64 }

    pub fn chance(&mut self, p: f64) -> bool { self.unit() < p }

    pub fn of<T: Clone>(&mut self, v: &[T]) -> T { v[self.below(v.len())].clone() }

    /// `n` different numbers below `end`, in order.
    pub fn some(&mut self, n: usize, end: usize) -> Vec<usize> {
        let mut all: Vec<usize> = (0..end).collect();
        for i in 0..n.min(end) { let j = i + self.below(end - i); all.swap(i, j); }
        all.truncate(n);
        all.sort();
        all
    }
}
