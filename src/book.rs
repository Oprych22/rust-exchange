//! The order book: orders that wait, best price first, then earliest first.
use crate::ids::Ids;
use crate::types::{Command, Event, Price, Quantity, RejectReason, Side};
use crate::waiting::{Queue, Waiting};

/// One price, and the orders waiting at it.
struct Level {
    price: Price,
    queue: Queue,
}

/// The prices on one side that have orders waiting, best price last. Most of the work is at the best price, and the end
/// is the cheapest place in a `Vec` to look at, add to and take from.
struct Levels {
    side: Side,
    levels: Vec<Level>,
}

impl Levels {
    fn new(side: Side) -> Self {
        Self {
            side,
            levels: Vec::new(),
        }
    }

    fn best(&self) -> Option<Price> {
        self.levels.last().map(|level| level.price)
    }

    /// `Ok` with where the price is, or `Err` with where it would go.
    fn find(&self, price: Price) -> Result<usize, usize> {
        match self.side {
            Side::Buy => self
                .levels
                .binary_search_by(|level| level.price.cmp(&price)),
            // Swapped, because the best sell is the lowest price.
            Side::Sell => self
                .levels
                .binary_search_by(|level| price.cmp(&level.price)),
        }
    }

    /// The queue at this price, making an empty one if there is none.
    fn queue_for(&mut self, price: Price) -> &mut Queue {
        let position = match self.find(price) {
            Ok(position) => position,
            Err(position) => {
                let queue = Queue::new();
                self.levels.insert(position, Level { price, queue });
                position
            }
        };
        &mut self.levels[position].queue
    }
}

pub struct OrderBook {
    buys: Levels,
    sells: Levels,
    /// The orders themselves. The queues above hold places in it.
    waiting: Waiting,
    /// Where each waiting order is.
    places: Ids,
}

impl Default for OrderBook {
    fn default() -> Self {
        Self::new()
    }
}

impl OrderBook {
    pub fn new() -> Self {
        Self {
            buys: Levels::new(Side::Buy),
            sells: Levels::new(Side::Sell),
            waiting: Waiting::new(),
            places: Ids::new(),
        }
    }
    pub fn execute(&mut self, command: Command, events: &mut Vec<Event>) {
        match command {
            Command::Limit {
                id,
                side,
                price,
                quantity,
            } => {
                // a rejected order must leave the book unchanged, so check first
                let problem = if price.0 == 0 {
                    Some(RejectReason::ZeroPrice)
                } else if quantity.0 == 0 {
                    Some(RejectReason::ZeroQuantity)
                } else if self.places.contains(id) {
                    Some(RejectReason::DuplicateId)
                } else {
                    None
                };
                if let Some(reason) = problem {
                    events.push(Event::Rejected { id, reason });
                    return;
                }

                events.push(Event::Accepted { id });

                let matching_side = match side {
                    Side::Sell => &mut self.buys,
                    Side::Buy => &mut self.sells,
                };
                let mut left = quantity.0;

                // 1. match against the other side, reducing `left`
                while left > 0 {
                    // the best price on the other side
                    let Some(level) = matching_side.levels.last_mut() else {
                        break;
                    };
                    let best = level.price;

                    let prices_agree = match side {
                        Side::Buy => best <= price,
                        Side::Sell => best >= price,
                    };
                    if !prices_agree {
                        break;
                    }

                    // the earliest order at that price
                    let place = level.queue.first();
                    let maker = self.waiting.get_mut(place);

                    let traded = left.min(maker.quantity.0);

                    left -= traded;
                    maker.quantity.0 -= traded;

                    events.push(Event::Traded {
                        taker: id,
                        maker: maker.id,
                        price: best,
                        quantity: Quantity(traded),
                    });

                    if maker.quantity.0 == 0 {
                        self.places.remove(maker.id);
                        self.waiting.remove(&mut level.queue, place);
                        if level.queue.is_empty() {
                            matching_side.levels.pop();
                        }
                    }
                }

                // 2. if left > 0, add what remains to the book (your existing code)
                if left > 0 {
                    let order_side = match side {
                        Side::Sell => &mut self.sells,
                        Side::Buy => &mut self.buys,
                    };

                    let queue = order_side.queue_for(price);
                    let place = self.waiting.push(queue, id, side, price, Quantity(left));
                    self.places.insert(id, place);
                }
            }
            Command::Cancel { id } => {
                // taking the entry out also frees the id to be used again
                let Some(place) = self.places.remove(id) else {
                    events.push(Event::Rejected {
                        id,
                        reason: RejectReason::UnknownId,
                    });
                    return;
                };

                let order = self.waiting.get(place);
                let (side, price) = (order.side, order.price);
                events.push(Event::Cancelled {
                    id,
                    quantity: order.quantity,
                });

                // most orders have others on both sides, and then the price does not need finding
                if self.waiting.remove_from_middle(place) {
                    return;
                }

                let order_side = match side {
                    Side::Sell => &mut self.sells,
                    Side::Buy => &mut self.buys,
                };
                // `places` and the queues always change together, so this must succeed
                let position = order_side
                    .find(price)
                    .expect("a waiting order has a queue at its price");
                let queue = &mut order_side.levels[position].queue;
                self.waiting.remove(queue, place);

                if queue.is_empty() {
                    order_side.levels.remove(position);
                }
            }
        }
    } // adds to events, never clears it
    pub fn best_bid(&self) -> Option<Price> {
        self.buys.best()
    } // highest waiting buy
    pub fn best_ask(&self) -> Option<Price> {
        self.sells.best()
    } // lowest waiting sell
    /// The best `count` prices on one side, best first, with the total quantity waiting at each.
    pub fn best_prices(&self, side: Side, count: usize) -> Vec<(Price, u64)> {
        let order_side = match side {
            Side::Buy => &self.buys,
            Side::Sell => &self.sells,
        };
        let best_first = order_side.levels.iter().rev().take(count);
        best_first
            .map(|level| (level.price, self.waiting.total(&level.queue)))
            .collect()
    }
    pub fn quantity_at(&self, side: Side, price: Price) -> u64 {
        let order_side = match side {
            Side::Sell => &self.sells,
            Side::Buy => &self.buys,
        };

        match order_side.find(price) {
            Ok(position) => self.waiting.total(&order_side.levels[position].queue),
            Err(_) => 0,
        }
    }
    pub fn order_count(&self) -> usize {
        self.places.len()
    } // waiting orders
}
