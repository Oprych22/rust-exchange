//! Finds where a waiting order is from its id. The market uses another of these to find whose order it is.
//!
//! The market gives out ids that count up, so the recent ones sit in a plain list: the id says which position to look at,
//! with nothing to search. Every other id goes in a map. That keeps two promises: any id at all still works, and one
//! old order, or one id far ahead of the rest, cannot make the list huge.

use std::collections::HashMap;

use crate::id_hash::IdHash;
use crate::types::OrderId;
use crate::waiting::{NONE, Place};

/// The list's greatest length. At 4 bytes each that is 1 MB for each book. Reaching it costs a pause of up to 0.7 ms while
/// waiting orders move to the map; a shorter list pauses for about as long, but more often (`docs/speed.md`).
const LONGEST: usize = 1 << 18;
/// How many ids in a row may be missing from the list. Each one takes up an unused position.
const FURTHEST_JUMP: usize = 1_024;

pub struct Ids {
    /// The id that position 0 of `recent` stands for. It only ever goes up, and it decides where an id lives: from here
    /// on in `recent`, below it in `others`. So there is never a need to look in both.
    first: u64,
    /// `NONE` where that id is not waiting.
    recent: Vec<Place>,
    others: HashMap<OrderId, Place, IdHash>,
    /// Ids in `recent` that are waiting.
    recent_count: usize,
}

impl Ids {
    pub fn new() -> Self {
        Self {
            first: 0,
            recent: Vec::new(),
            others: HashMap::default(),
            recent_count: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.recent_count + self.others.len()
    }

    pub fn contains(&self, id: OrderId) -> bool {
        self.get(id).is_some()
    }

    pub fn get(&self, id: OrderId) -> Option<Place> {
        match self.position(id) {
            Some(position) => self
                .recent
                .get(position)
                .copied()
                .filter(|&place| place != NONE),
            None => self.others.get(&id).copied(),
        }
    }

    /// Adds an id that is not here yet.
    pub fn insert(&mut self, id: OrderId, place: Place) {
        let Some(mut position) = self.position(id) else {
            self.others.insert(id, place);
            return;
        };

        if position >= self.recent.len() {
            if position >= LONGEST || position - self.recent.len() > FURTHEST_JUMP {
                self.start_again_at(id);
                position = 0;
            }
            self.recent.resize(position + 1, NONE);
        }
        self.recent[position] = place;
        self.recent_count += 1;
    }

    /// Takes the id out and returns its place, or `None` if it was not here.
    pub fn remove(&mut self, id: OrderId) -> Option<Place> {
        let Some(position) = self.position(id) else {
            return self.others.remove(&id);
        };
        let place = std::mem::replace(self.recent.get_mut(position)?, NONE);
        if place == NONE {
            return None;
        }
        self.recent_count -= 1;
        Some(place)
    }

    /// Where `recent` has this id, or would if it were longer. `None` for an id that belongs in `others`.
    fn position(&self, id: OrderId) -> Option<usize> {
        // `checked_sub` is `None` when the answer would be below zero.
        id.0.checked_sub(self.first)
            .map(|position| position as usize)
    }

    /// Moves what is still waiting to the map, and starts an empty list at this id. The list keeps its memory.
    fn start_again_at(&mut self, id: OrderId) {
        for (position, &place) in self.recent.iter().enumerate() {
            if place != NONE {
                let id = OrderId(self.first + position as u64);
                self.others.insert(id, place);
            }
        }
        self.recent.clear();
        self.recent_count = 0;
        self.first = id.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generator::Random;

    /// Does the same random work on this and on Rust's own map. `id_from` gets a random number and the step.
    fn compare(id_from: impl Fn(&mut Random, u64) -> u64) {
        for seed in 1..=3 {
            let mut random = Random::new(seed);
            let mut ids = Ids::new();
            let mut simple = HashMap::new();
            for step in 0..100_000 {
                let id = OrderId(id_from(&mut random, step));
                let waiting = simple.contains_key(&id);
                assert_eq!(ids.contains(id), waiting, "{id:?}");
                assert_eq!(ids.get(id), simple.get(&id).copied(), "{id:?}");
                if random.below(3) == 0 {
                    assert_eq!(ids.remove(id), simple.remove(&id), "{id:?}");
                } else if !waiting {
                    ids.insert(id, step as Place);
                    simple.insert(id, step as Place);
                }
                assert_eq!(ids.len(), simple.len());
                assert!(ids.recent.len() <= LONGEST);
            }
            for (id, place) in simple {
                assert_eq!(ids.remove(id), Some(place), "{id:?}");
            }
            assert_eq!(ids.len(), 0);
        }
    }

    #[test]
    fn ids_that_count_up() {
        compare(|random, step| (step + 100).saturating_sub(random.below(200)));
    }

    /// About 2 million ids go by, so the list fills and starts again several times with orders still waiting.
    #[test]
    fn ids_that_outgrow_the_list() {
        compare(|random, step| (step * 20 + 100_000).saturating_sub(random.below(100_000)));
    }

    #[test]
    fn ids_that_jump_ahead_and_come_back() {
        compare(|random, step| step / 1_000 * 5_000 + random.below(3_000));
    }

    #[test]
    fn ids_from_both_ends_and_with_a_pattern() {
        compare(|random, _| match random.below(3) {
            0 => u64::MAX - random.below(2_000),
            1 => random.below(2_000),
            _ => random.below(2_000) << 40,
        });
    }

    /// Ids below the start of the list live in the map, whether they were moved there or arrived late.
    #[test]
    fn ids_below_the_list_are_found() {
        let mut ids = Ids::new();
        ids.insert(OrderId(5_000), 1);
        ids.insert(OrderId(10_000), 2); // too far ahead, so 5,000 moves to the map
        ids.insert(OrderId(4_000), 3); // before the list
        assert_eq!(ids.first, 10_000);
        for (id, place) in [(5_000, 1), (10_000, 2), (4_000, 3)] {
            assert!(ids.contains(OrderId(id)));
            assert_eq!(ids.remove(OrderId(id)), Some(place));
            assert_eq!(ids.remove(OrderId(id)), None);
        }
    }
}
