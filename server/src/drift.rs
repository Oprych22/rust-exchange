//! How far each stock's price has drifted. Without it prices only move when someone trades, a rise says nothing about
//! what comes next, and there is no trend to follow.

use exchange::generator::Random;
use exchange::types::StockId;

use crate::stocks::STOCKS;

/// A stock takes a step on every this many of its turns, so that prices move no faster with many bots than with few.
const TURNS_PER_STEP: u32 = 4;
/// One step in this many picks a new direction.
const SPELL: u64 = 10;

#[derive(Clone, Copy)]
enum Direction {
    Up,
    Down,
    Still,
}

/// Every stock goes through short spells of rising, falling or standing still, a penny at a time.
pub struct Drift {
    // The place in both lists is the `StockId`.
    directions: Vec<Direction>,
    moved: Vec<i64>,
    /// Turns since the last step.
    turns: Vec<u32>,
}

impl Default for Drift {
    fn default() -> Self {
        Self {
            directions: vec![Direction::Still; STOCKS.len()],
            moved: vec![0; STOCKS.len()],
            turns: vec![0; STOCKS.len()],
        }
    }
}

impl Drift {
    pub fn new() -> Self {
        Self::default()
    }

    /// Pence from each stock's opening price.
    pub fn moved(&self) -> &[i64] {
        &self.moved
    }

    /// Counts a turn in one stock, and moves its price on if it is time for a step.
    pub fn turn(&mut self, stock: StockId, random: &mut Random) {
        let turns = &mut self.turns[stock.0];
        *turns += 1;
        if *turns < TURNS_PER_STEP {
            return;
        }
        *turns = 0;
        let direction = &mut self.directions[stock.0];
        if random.below(SPELL) == 0 {
            *direction = match random.below(3) {
                0 => Direction::Up,
                1 => Direction::Down,
                _ => Direction::Still,
            };
        }
        let step = match direction {
            Direction::Up => 1,
            Direction::Down => -1,
            Direction::Still => 0,
        };
        // Never near zero, however long the bots run.
        let most = STOCKS[stock.0].opening.0 as i64 / 2;
        self.moved[stock.0] = (self.moved[stock.0] + step).clamp(-most, most);
    }
}
