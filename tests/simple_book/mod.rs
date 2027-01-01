//! The first version of the order book, kept only to check the fast one against. Do not make it faster.
use exchange::types::{Command, Event, OrderId, Price, Quantity, RejectReason, Side};
use std::collections::{BTreeMap, HashMap, VecDeque};

pub struct Order {
    id: OrderId,
    quantity: Quantity,
}
pub struct SimpleBook {
    buys: BTreeMap<Price, VecDeque<Order>>,
    sells: BTreeMap<Price, VecDeque<Order>>,
    orders: HashMap<OrderId, (Side, Price)>,
}

impl SimpleBook {
    pub fn new() -> Self {
        Self {
            buys: BTreeMap::new(),
            sells: BTreeMap::new(),
            orders: HashMap::new(),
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
                } else if self.orders.contains_key(&id) {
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
                    let best = match side {
                        Side::Buy => matching_side.keys().next().copied(),
                        Side::Sell => matching_side.keys().next_back().copied(),
                    };
                    let Some(best) = best else { break };

                    let prices_agree = match side {
                        Side::Buy => best <= price,
                        Side::Sell => best >= price,
                    };
                    if !prices_agree {
                        break;
                    }

                    // the earliest order at that price
                    let Some(queue) = matching_side.get_mut(&best) else {
                        break;
                    };
                    let Some(maker) = queue.front_mut() else {
                        break;
                    };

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
                        self.orders.remove(&maker.id);
                        queue.pop_front();
                    }

                    if queue.is_empty() {
                        matching_side.remove(&best);
                    }
                }

                // 2. if left > 0, add what remains to the book (your existing code)
                if left > 0 {
                    let order_side = match side {
                        Side::Sell => &mut self.sells,
                        Side::Buy => &mut self.buys,
                    };

                    order_side.entry(price).or_default().push_back(Order {
                        id,
                        quantity: Quantity(left),
                    });

                    self.orders.insert(id, (side, price));
                }
            }
            Command::Cancel { id } => {
                // taking the entry out also frees the id to be used again
                let Some((side, price)) = self.orders.remove(&id) else {
                    events.push(Event::Rejected {
                        id,
                        reason: RejectReason::UnknownId,
                    });
                    return;
                };

                let order_side = match side {
                    Side::Sell => &mut self.sells,
                    Side::Buy => &mut self.buys,
                };

                // `orders` and the queues always change together, so both lookups must succeed
                let queue = order_side
                    .get_mut(&price)
                    .expect("a waiting order has a queue at its price");
                let position = queue
                    .iter()
                    .position(|order| order.id == id)
                    .expect("a waiting order is in the queue at its price");

                if let Some(order) = queue.remove(position) {
                    events.push(Event::Cancelled {
                        id,
                        quantity: order.quantity,
                    });
                }

                if queue.is_empty() {
                    order_side.remove(&price);
                }
            }
        }
    } // adds to events, never clears it
    /// The best `count` prices on one side, best first, with the total quantity waiting at each.
    pub fn best_prices(&self, side: Side, count: usize) -> Vec<(Price, u64)> {
        let total = |(price, queue): (&Price, &VecDeque<Order>)| {
            let quantity = queue.iter().map(|order| u64::from(order.quantity.0)).sum();
            (*price, quantity)
        };
        // A `BTreeMap` runs from low to high, so the best buys are at the far end. `rev()` gives a different type
        // from the plain iterator, so each arm finishes its own `Vec`.
        match side {
            Side::Buy => self.buys.iter().rev().take(count).map(total).collect(),
            Side::Sell => self.sells.iter().take(count).map(total).collect(),
        }
    }
    pub fn order_count(&self) -> usize {
        self.orders.len()
    } // waiting orders
}
