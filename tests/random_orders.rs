//! Rules that must hold for any orders at all. Run with `cargo test --test random_orders`.
//!
//! These tests do not work out what the right trades are. They check what must always be true.

use std::collections::{HashMap, HashSet};

use exchange::book::OrderBook;
use exchange::generator::{commands, to_line};
use exchange::reader::read_commands;
use exchange::types::{Command, Event, OrderId, Price, RejectReason, Side};

const SEEDS: std::ops::RangeInclusive<u64> = 1..=20;
const COUNT: usize = 10_000;

/// What should be left of an order, worked out from the commands and events alone.
struct Expected {
    side: Side,
    price: Price,
    left: u32,
}

/// Takes `quantity` off an order, which must have at least that much left.
fn take(waiting: &mut HashMap<OrderId, Expected>, id: OrderId, quantity: u32) {
    let order = waiting
        .get_mut(&id)
        .expect("traded an order that is not live");
    assert!(quantity > 0, "traded nothing with {id:?}");
    assert!(quantity <= order.left, "traded more than {id:?} had left");
    order.left -= quantity;
}

fn check_quantities(
    book: &OrderBook,
    waiting: &HashMap<OrderId, Expected>,
    prices: &HashSet<u64>,
    at: &str,
) {
    for side in [Side::Buy, Side::Sell] {
        let mut totals: HashMap<u64, u64> = HashMap::new();
        for order in waiting.values().filter(|order| order.side == side) {
            *totals.entry(order.price.0).or_default() += order.left as u64;
        }
        for &price in prices {
            assert_eq!(
                book.quantity_at(side, Price(price)),
                totals.get(&price).copied().unwrap_or(0),
                "{side:?} at {price}, {at}"
            );
        }
    }
}

#[test]
fn book_never_crosses() {
    for seed in SEEDS {
        let mut book = OrderBook::new();
        let mut events = Vec::new();
        for (index, command) in commands(seed, COUNT).into_iter().enumerate() {
            events.clear();
            book.execute(command, &mut events);
            if let (Some(bid), Some(ask)) = (book.best_bid(), book.best_ask()) {
                assert!(bid < ask, "{bid:?} {ask:?}, seed {seed}, command {index}");
            }
        }
    }
}

#[test]
fn no_quantity_appears_or_disappears() {
    for seed in SEEDS {
        let mut book = OrderBook::new();
        let mut waiting = HashMap::new();
        let mut prices = HashSet::new();
        let mut events = Vec::new();

        for (index, command) in commands(seed, COUNT).into_iter().enumerate() {
            events.clear();
            book.execute(command, &mut events);

            for event in &events {
                match event {
                    Event::Accepted { id } => {
                        let Command::Limit {
                            side,
                            price,
                            quantity,
                            ..
                        } = command
                        else {
                            panic!("accepted a cancel");
                        };
                        prices.insert(price.0);
                        let left = quantity.0;
                        waiting.insert(*id, Expected { side, price, left });
                    }
                    Event::Traded {
                        taker,
                        maker,
                        quantity,
                        ..
                    } => {
                        take(&mut waiting, *taker, quantity.0);
                        take(&mut waiting, *maker, quantity.0);
                    }
                    Event::Cancelled { id, quantity } => {
                        let order = waiting.remove(id).expect("cancelled an unknown order");
                        assert_eq!(quantity.0, order.left, "cancelled {id:?}");
                    }
                    Event::Rejected { .. } => {}
                }
            }
            waiting.retain(|_, order| order.left > 0);

            let at = format!("seed {seed}, command {index}");
            assert_eq!(book.order_count(), waiting.len(), "{at}");
            // Adding up every price is slow, so do it every 100 commands and at the end.
            if index % 100 == 0 || index == COUNT - 1 {
                check_quantities(&book, &waiting, &prices, &at);
            }
        }
    }
}

#[test]
fn trades_respect_both_limits() {
    for seed in SEEDS {
        let mut book = OrderBook::new();
        let mut limits = HashMap::new();
        let mut events = Vec::new();

        for command in commands(seed, COUNT) {
            events.clear();
            book.execute(command, &mut events);
            let Command::Limit {
                id, side, price, ..
            } = command
            else {
                continue;
            };

            for event in &events {
                match event {
                    Event::Accepted { .. } => {
                        limits.insert(id, (side, price));
                    }
                    Event::Traded {
                        taker,
                        maker,
                        price: traded,
                        ..
                    } => {
                        let (maker_side, maker_price) = limits[maker];
                        assert_eq!(*taker, id);
                        assert_ne!(maker_side, side, "both orders on one side");
                        assert_eq!(*traded, maker_price);
                        match side {
                            Side::Buy => assert!(*traded <= price),
                            Side::Sell => assert!(*traded >= price),
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

fn all_events(seed: u64) -> Vec<Event> {
    let mut book = OrderBook::new();
    let mut events = Vec::new();
    for command in commands(seed, COUNT) {
        book.execute(command, &mut events);
    }
    events
}

#[test]
fn same_input_same_events() {
    for seed in SEEDS {
        // `assert!`, because `assert_eq!` would print thousands of events on failure.
        assert!(all_events(seed) == all_events(seed), "seed {seed}");
    }
}

#[test]
fn generator_covers_every_case() {
    for seed in SEEDS {
        let events = all_events(seed);
        let rejected = |wanted: RejectReason| {
            events
                .iter()
                .any(|event| matches!(event, Event::Rejected { reason, .. } if *reason == wanted))
        };

        assert!(events.iter().any(|e| matches!(e, Event::Traded { .. })));
        assert!(events.iter().any(|e| matches!(e, Event::Cancelled { .. })));
        assert!(rejected(RejectReason::ZeroPrice), "seed {seed}");
        assert!(rejected(RejectReason::ZeroQuantity), "seed {seed}");
        assert!(rejected(RejectReason::DuplicateId), "seed {seed}");
        assert!(rejected(RejectReason::UnknownId), "seed {seed}");
    }
}

#[test]
fn generated_file_reads_back() {
    for seed in SEEDS {
        let original = commands(seed, COUNT);
        let text: String = original.iter().map(|c| to_line(c) + "\n").collect();
        assert!(read_commands(&text) == Ok(original), "seed {seed}");
    }
}
