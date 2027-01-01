//! How a bot decides what to do. A habit only looks and decides; `bots` sends the orders.

use exchange::generator::Random;
use exchange::types::{Price, Quantity, Side};

const LARGEST_ORDER: u64 = 5;
/// How many trades back `Trend` looks.
const TREND_TRADES: usize = 10;
/// How many trades `Dips` takes its average over.
const AVERAGE_TRADES: usize = 20;

/// What a bot sees of one stock, which is no more than a person can. `'a` says that it only borrows the trades, so it
/// cannot outlive them. C#: a `ref struct` holding a `ReadOnlySpan<Price>`.
pub struct Seen<'a> {
    /// The best price someone will pay. The bot has already cancelled its own orders.
    pub bid: Option<Price>,
    /// The best price someone will sell at.
    pub offer: Option<Price>,
    /// Oldest first.
    pub trades: &'a [Price],
}

/// The order a habit wants to place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plan {
    pub side: Side,
    pub price: Price,
    pub quantity: Quantity,
}

/// C#: an interface. `Send + Sync` promises that other threads may use it, because a server task can move between
/// threads.
pub trait Habit: Send + Sync {
    /// As shown on the page.
    fn name(&self) -> &'static str;
    /// `None` is doing nothing this time.
    fn decide(&self, seen: &Seen, random: &mut Random) -> Option<Plan>;
}

/// Buys or sells at once, whatever the price is doing.
pub struct CoinToss;

impl Habit for CoinToss {
    fn name(&self) -> &'static str {
        "Random"
    }

    fn decide(&self, seen: &Seen, random: &mut Random) -> Option<Plan> {
        let side = if random.below(2) == 0 {
            Side::Buy
        } else {
            Side::Sell
        };
        take(side, seen, random)
    }
}

/// Buys at once after a rise and sells at once after a fall.
pub struct Trend {
    /// In pence.
    pub smallest_move: u64,
}

impl Habit for Trend {
    fn name(&self) -> &'static str {
        "Trend"
    }

    fn decide(&self, seen: &Seen, random: &mut Random) -> Option<Plan> {
        let newest = *seen.trades.last()?;
        // `?` returns `None` from here if there are too few trades.
        let earlier = seen.trades[seen.trades.len().checked_sub(TREND_TRADES + 1)?];
        let side = moved(earlier, newest, self.smallest_move)?;
        take(side, seen, random)
    }
}

/// Offers to buy when the price is below its recent average, and to sell when it is above. It waits for someone to take
/// its price rather than taking theirs.
pub struct Dips {
    /// In pence.
    pub smallest_move: u64,
}

impl Habit for Dips {
    fn name(&self) -> &'static str {
        "Dips"
    }

    fn decide(&self, seen: &Seen, random: &mut Random) -> Option<Plan> {
        let newest = *seen.trades.last()?;
        let recent = &seen.trades[seen.trades.len().checked_sub(AVERAGE_TRADES)?..];
        let total: u64 = recent.iter().map(|price| price.0).sum();
        let average = Price(total / AVERAGE_TRADES as u64);

        // A penny better than the best price, unless that would trade at once.
        let (bid, offer) = (seen.bid?.0, seen.offer?.0);
        let (side, price) = match moved(average, newest, self.smallest_move)? {
            Side::Buy => (Side::Sell, if offer - 1 > bid { offer - 1 } else { offer }),
            Side::Sell => (Side::Buy, if bid + 1 < offer { bid + 1 } else { bid }),
        };
        Some(Plan {
            side,
            price: Price(price),
            quantity: quantity(random),
        })
    }
}

/// `Buy` for a rise, `Sell` for a fall, `None` for less than `smallest` either way.
fn moved(from: Price, to: Price, smallest: u64) -> Option<Side> {
    if from.0.abs_diff(to.0) < smallest {
        None
    } else if to > from {
        Some(Side::Buy)
    } else {
        Some(Side::Sell)
    }
}

/// An order that trades at once, at the best price there is.
fn take(side: Side, seen: &Seen, random: &mut Random) -> Option<Plan> {
    let price = match side {
        Side::Buy => seen.offer?,
        Side::Sell => seen.bid?,
    };
    Some(Plan {
        side,
        price,
        quantity: quantity(random),
    })
}

fn quantity(random: &mut Random) -> Quantity {
    Quantity(1 + random.below(LARGEST_ORDER) as u32)
}
