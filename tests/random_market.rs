//! Money rules that must hold for any orders at all. Run with `cargo test --test random_market`.

use std::collections::HashMap;

use exchange::generator::commands;
use exchange::market::Market;
use exchange::types::{Command, OrderId, Refusal, Side, StockId, TraderId};

const SEEDS: std::ops::RangeInclusive<u64> = 1..=20;
const COUNT: usize = 10_000;
const PEOPLE: u64 = 10;
const STOCKS: u64 = 3;

/// What happened over one run, to show the run was a fair test.
#[derive(Default)]
struct Seen {
    trades: usize,
    cancels: usize,
    refusals: Vec<Refusal>,
}

/// Shares generated orders among ten people and three stocks, and calls `check` after every request.
fn run(seed: u64, mut check: impl FnMut(&Market, &[TraderId], &str)) -> Seen {
    let mut market = Market::new(STOCKS as usize);
    let people: Vec<TraderId> = (0..PEOPLE)
        .map(|number| {
            market
                .add_trader(&format!("person {number}"), 1_000_000, 100)
                .unwrap()
        })
        .collect();
    let mut market_ids: HashMap<OrderId, OrderId> = HashMap::new();
    let mut seen = Seen::default();

    for (index, command) in commands(seed, COUNT).into_iter().enumerate() {
        let refused = match command {
            Command::Limit {
                id,
                side,
                price,
                quantity,
            } => {
                let person = people[(id.0 % PEOPLE) as usize];
                let stock = StockId((id.0 / PEOPLE % STOCKS) as usize);
                match market.place(person, stock, side, price, quantity) {
                    Ok(placed) => {
                        seen.trades += placed.trades.len();
                        market_ids.insert(id, placed.order);
                        None
                    }
                    Err(refusal) => Some(refusal),
                }
            }
            Command::Cancel { id } => {
                let person = people[(id.0 % PEOPLE) as usize];
                let order = market_ids.get(&id).copied().unwrap_or(OrderId(u64::MAX));
                match market.cancel(person, order) {
                    Ok(_) => {
                        seen.cancels += 1;
                        None
                    }
                    Err(refusal) => Some(refusal),
                }
            }
        };
        seen.refusals.extend(refused);
        check(&market, &people, &format!("seed {seed}, request {index}"));
    }
    seen
}

#[test]
fn cash_and_shares_never_change_in_total() {
    for seed in SEEDS {
        run(seed, |market, people, at| {
            let (mut cash, mut shares) = (0, [0; STOCKS as usize]);
            for &person in people {
                let account = market.view(person).unwrap().account;
                cash += account.free_cash + account.held_cash;
                for (total, own) in shares.iter_mut().zip(&account.shares) {
                    *total += own.free + own.held;
                }
            }
            assert_eq!(cash, PEOPLE * 1_000_000, "{at}");
            assert_eq!(shares, [PEOPLE * 100; STOCKS as usize], "{at}");
        });
    }
}

#[test]
fn set_aside_matches_waiting_orders() {
    for seed in SEEDS {
        run(seed, |market, people, at| {
            for &person in people {
                let view = market.view(person).unwrap();
                let (mut cash, mut shares) = (0, [0; STOCKS as usize]);
                for order in &view.orders {
                    let left = u64::from(order.left.0);
                    match order.side {
                        Side::Buy => cash += order.price.0 * left,
                        Side::Sell => shares[order.stock.0] += left,
                    }
                }
                let account = view.account;
                let held: Vec<u64> = account.shares.iter().map(|own| own.held).collect();
                assert_eq!(account.held_cash, cash, "{at}");
                assert_eq!(held, shares, "{at}");
            }
        });
    }
}

#[test]
fn the_run_covers_every_case() {
    for seed in SEEDS {
        let seen = run(seed, |_, _, _| {});
        assert!(seen.trades > 0 && seen.cancels > 0, "seed {seed}");
        assert!(
            seen.refusals.contains(&Refusal::NotEnoughCash),
            "seed {seed}"
        );
        assert!(
            seen.refusals.contains(&Refusal::NotEnoughShares),
            "seed {seed}"
        );
        assert!(
            seen.refusals
                .iter()
                .any(|r| matches!(r, Refusal::WouldTradeWithYourself { .. })),
            "seed {seed}"
        );
    }
}
