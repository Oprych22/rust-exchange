//! Repeatable random orders for tests and timing: the same seed always gives the same commands. The bots use its random
//! numbers too.

use crate::types::{Command, OrderId, Price, Quantity, Side};

/// SplitMix64, a small well-known random number generator.
pub struct Random {
    state: u64,
}

impl Random {
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next(&mut self) -> u64 {
        // The method wants overflow to wrap around; plain `+` and `*` would panic in a debug build.
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number from 0 up to, but not including, `limit`.
    pub fn below(&mut self, limit: u64) -> u64 {
        self.next() % limit
    }
}

/// How far back a cancel or a repeated id may reach.
const RECENT_IDS: u64 = 100;

/// Makes about 58% new orders, 40% cancels of recent ids and 2% commands meant to be rejected.
pub fn commands(seed: u64, count: usize) -> Vec<Command> {
    let mut random = Random::new(seed);
    let mut last_id = 0; // ids are issued as 1, 2, 3, ...
    let mut commands = Vec::with_capacity(count);

    for _ in 0..count {
        let command = match random.below(100) {
            // Nothing can be cancelled or repeated until one id has been issued.
            0..58 => new_order(&mut random, &mut last_id),
            _ if last_id == 0 => new_order(&mut random, &mut last_id),
            58..98 => Command::Cancel {
                id: recent_id(&mut random, last_id),
            },
            _ => invalid(&mut random, &mut last_id),
        };
        commands.push(command);
    }

    commands
}

/// How many orders `busy_commands` keeps waiting, about 50 at each price.
const BUSY_WAITING: usize = 10_000;

/// A deep book where most orders are cancelled, not traded, as on a real exchange. Almost every cancel succeeds.
///
/// Buys wait at 9,900 to 9,999 and sells at 10,001 to 10,100. One new order in 20 is priced to trade at once.
pub fn busy_commands(seed: u64, count: usize) -> Vec<Command> {
    let mut random = Random::new(seed);
    let mut last_id = 0;
    // Ids not cancelled yet. A few have already traded, so cancelling those is rejected.
    let mut waiting: Vec<OrderId> = Vec::new();
    let mut commands = Vec::with_capacity(count);

    for _ in 0..count {
        // Mostly new orders until the book is full, then as many cancels as new orders.
        let cancel_chance = if waiting.len() < BUSY_WAITING { 10 } else { 90 };
        if !waiting.is_empty() && random.below(100) < cancel_chance {
            let position = random.below(waiting.len() as u64) as usize;
            commands.push(Command::Cancel {
                id: waiting.swap_remove(position),
            });
            continue;
        }

        last_id += 1;
        let id = OrderId(last_id);
        let away = 1 + random.below(100);
        let trades_now = random.below(20) == 0;
        let (side, price) = match (random.below(2), trades_now) {
            (0, false) => (Side::Buy, 10_000 - away),
            (0, true) => (Side::Buy, 10_005),
            (_, false) => (Side::Sell, 10_000 + away),
            (_, true) => (Side::Sell, 9_995),
        };
        commands.push(Command::Limit {
            id,
            side,
            price: Price(price),
            quantity: Quantity(1 + random.below(100) as u32),
        });
        waiting.push(id);
    }

    commands
}

fn new_order(random: &mut Random, last_id: &mut u64) -> Command {
    *last_id += 1;
    order(random, OrderId(*last_id))
}

/// A valid order: price 9,950 to 10,050, quantity 1 to 100.
fn order(random: &mut Random, id: OrderId) -> Command {
    Command::Limit {
        id,
        side: if random.below(2) == 0 {
            Side::Buy
        } else {
            Side::Sell
        },
        price: Price(9_950 + random.below(101)),
        quantity: Quantity(1 + random.below(100) as u32),
    }
}

/// One of the last `RECENT_IDS` ids. It may already be filled or cancelled.
fn recent_id(random: &mut Random, last_id: u64) -> OrderId {
    OrderId(last_id - random.below(last_id.min(RECENT_IDS)))
}

fn invalid(random: &mut Random, last_id: &mut u64) -> Command {
    match random.below(4) {
        0 => {
            *last_id += 1;
            Command::Limit {
                id: OrderId(*last_id),
                side: Side::Buy,
                price: Price(0),
                quantity: Quantity(1),
            }
        }
        1 => {
            *last_id += 1;
            Command::Limit {
                id: OrderId(*last_id),
                side: Side::Sell,
                price: Price(10_000),
                quantity: Quantity(0),
            }
        }
        // A repeated id is only rejected if that order is still waiting.
        2 => {
            let id = recent_id(random, *last_id);
            order(random, id)
        }
        // An id that is never issued.
        _ => Command::Cancel {
            id: OrderId(u64::MAX),
        },
    }
}

/// One command in the file format that `reader` understands.
pub fn to_line(command: &Command) -> String {
    match command {
        Command::Limit {
            id,
            side,
            price,
            quantity,
        } => {
            let letter = match side {
                Side::Buy => 'B',
                Side::Sell => 'S',
            };
            format!("{letter},{},{},{}", id.0, price.0, quantity.0)
        }
        Command::Cancel { id } => format!("C,{}", id.0),
    }
}
