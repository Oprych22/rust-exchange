//! A quick hash for order ids.
//!
//! Rust's own hash is built so that nobody can choose keys that all land in the same place and slow the map down. That
//! costs a lot for a single number. The market gives out its own ids, so nobody can choose them and the protection is not
//! needed. Do not use this for ids that strangers choose. A file replayed with
//! `rust-exchange` brings its own ids, so only replay files you trust.

use std::hash::{BuildHasherDefault, Hasher};

/// What a `HashMap` needs in order to use `IdHasher`.
pub type IdHash = BuildHasherDefault<IdHasher>;

#[derive(Default)]
pub struct IdHasher(u64);

impl Hasher for IdHasher {
    /// Multiplying two `u64`s gives up to 128 bits. Joining the two halves lets every part of the id affect the low bits,
    /// which the map uses to pick a place. With the low half alone, ids such as 1 << 40, 2 << 40, ... would crowd together.
    fn write_u64(&mut self, number: u64) {
        let product = u128::from(self.0 ^ number) * 0x9E37_79B9_7F4A_7C15;
        self.0 = product as u64 ^ (product >> 64) as u64;
    }

    fn finish(&self) -> u64 {
        self.0
    }

    /// Every `Hasher` must have this. An `OrderId` is one `u64`, so it uses `write_u64` instead.
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.write_u64(u64::from(*byte));
        }
    }
}
