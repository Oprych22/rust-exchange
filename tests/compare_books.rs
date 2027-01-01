//! The fast book must do exactly what the simple one does. Run with `cargo test --test compare_books`.

mod simple_book;

use exchange::book::OrderBook;
use exchange::generator::{Random, busy_commands, commands};
use exchange::types::{Command, OrderId, Price, Quantity, Side};
use simple_book::SimpleBook;

/// Runs both books side by side, comparing the events and what is left waiting after every command.
fn compare(commands: &[Command], name: &str) {
    let mut fast = OrderBook::new();
    let mut simple = SimpleBook::new();
    let (mut fast_events, mut simple_events) = (Vec::new(), Vec::new());

    for (index, command) in commands.iter().enumerate() {
        fast_events.clear();
        simple_events.clear();
        fast.execute(*command, &mut fast_events);
        simple.execute(*command, &mut simple_events);

        assert_eq!(fast_events, simple_events, "{name}, command {index}");
        assert_eq!(fast.order_count(), simple.order_count(), "{name}, {index}");
        // Every price is slow to compare, so do that now and then, and the best few each time.
        let count = if index % 500 == 0 { usize::MAX } else { 3 };
        for side in [Side::Buy, Side::Sell] {
            assert_eq!(
                fast.best_prices(side, count),
                simple.best_prices(side, count),
                "{name}, {side:?} after command {index}"
            );
        }
    }
}

#[test]
fn same_on_mixed_orders() {
    for seed in 1..=10 {
        compare(&commands(seed, 10_000), &format!("mixed, seed {seed}"));
    }
}

#[test]
fn same_on_a_deep_book() {
    for seed in 1..=3 {
        compare(&busy_commands(seed, 30_000), &format!("busy, seed {seed}"));
    }
}

/// Few orders at each of many prices, ids in no order and often reused, and big orders that clear many prices.
#[test]
fn same_with_many_prices_and_reused_ids() {
    for seed in 1..=10 {
        let mut random = Random::new(seed);
        let commands: Vec<Command> = (0..20_000)
            .map(|_| {
                let id = OrderId(random.below(3_000) << 40);
                if random.below(3) == 0 {
                    return Command::Cancel { id };
                }
                let (side, lowest) = match random.below(2) {
                    0 => (Side::Buy, 1),
                    _ => (Side::Sell, 4_000),
                };
                let most = if random.below(50) == 0 { 5_000 } else { 50 };
                Command::Limit {
                    id,
                    side,
                    price: Price(lowest + random.below(5_000)),
                    quantity: Quantity(1 + random.below(most) as u32),
                }
            })
            .collect();
        compare(&commands, &format!("wide, seed {seed}"));
    }
}
