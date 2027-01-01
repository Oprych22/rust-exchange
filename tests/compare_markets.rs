//! The fast market must do exactly what the simple one does. Run with `cargo test --test compare_markets`.

mod simple_market;

use exchange::generator::Random;
use exchange::market::Market;
use exchange::types::{OrderId, Price, Quantity, Refusal, Side, StockId, TraderId};
use simple_market::SimpleMarket;

const STOCKS: usize = 3;
const REQUESTS: usize = 20_000;

/// What happened over one run, to show the run was a fair test.
#[derive(Default)]
struct Seen {
    trades: usize,
    cancels: usize,
    refusals: Vec<Refusal>,
}

/// Sends the same random requests to both markets, comparing every answer and what the traders involved can see.
/// Some requests are nonsense on purpose: unknown traders and stocks, zeros, and other people's orders.
fn compare(seed: u64, cash: u64, shares: u64, spread: u64) -> Seen {
    let at = |index: usize| format!("seed {seed}, spread {spread}, request {index}");
    let mut random = Random::new(seed);
    let (mut fast, mut simple) = (Market::new(STOCKS), SimpleMarket::new(STOCKS));
    let mut traders = 0;
    let mut last_order = 0;
    let mut seen = Seen::default();

    for index in 0..REQUESTS {
        // Traders keep arriving, some with a name that is taken.
        if index % 1_000 == 0 {
            let name = format!("trader {}", random.below(30));
            let added = fast.add_trader(&name, cash, shares);
            assert_eq!(added, simple.add_trader(&name, cash, shares));
            traders += u64::from(added.is_ok());
            let joined = fast.join(&format!("person {index}"));
            assert_eq!(joined, simple.join(&format!("person {index}")));
            traders += 1;
        }
        // From 0 to one past the last: neither end is a trader.
        let trader = match random.below(500) {
            0 => TraderId(u64::MAX),
            _ => TraderId(random.below(traders + 2)),
        };

        let mut involved = vec![trader];
        if random.below(3) == 0 {
            let order = match random.below(500) {
                0 => OrderId(u64::MAX),
                1 => OrderId(random.below(last_order + 2)),
                // Half the time one of the trader's own, if there is one.
                _ => match simple.view(trader) {
                    Some(view) if !view.orders.is_empty() && random.below(2) == 0 => {
                        view.orders[random.below(view.orders.len() as u64) as usize].id
                    }
                    _ => OrderId((last_order + 1).saturating_sub(random.below(100))),
                },
            };
            let answer = fast.cancel(trader, order);
            assert_eq!(answer, simple.cancel(trader, order), "{}", at(index));
            seen.cancels += usize::from(answer.is_ok());
            seen.refusals.extend(answer.err());
        } else {
            let stock = StockId(match random.below(500) {
                0 => STOCKS,
                _ => random.below(STOCKS as u64) as usize,
            });
            let side = match random.below(2) {
                0 => Side::Buy,
                _ => Side::Sell,
            };
            let price = Price(match random.below(500) {
                0 => 0,
                1 => u64::MAX,
                _ => 100 + random.below(spread),
            });
            let most = if random.below(20) == 0 { 500 } else { 10 };
            let quantity = Quantity(random.below(most) as u32);

            let answer = fast.place(trader, stock, side, price, quantity);
            let expected = simple.place(trader, stock, side, price, quantity);
            assert_eq!(answer, expected, "{}", at(index));
            match answer {
                Ok(placed) => {
                    last_order = placed.order.0;
                    seen.trades += placed.trades.len();
                    let both = placed.trades.iter().flat_map(|t| [t.buyer, t.seller]);
                    involved.extend(both);
                }
                Err(refusal) => seen.refusals.push(refusal),
            }
        }

        // Everyone is slow to compare, so do that now and then, and those involved each time.
        if index % 500 == 0 {
            involved = (0..traders + 2).map(TraderId).collect();
        }
        for trader in involved {
            assert_eq!(fast.view(trader), simple.view(trader), "{}", at(index));
        }
        for stock in (0..STOCKS).map(StockId) {
            assert_eq!(fast.last_price(stock), simple.last_price(stock));
            for side in [Side::Buy, Side::Sell] {
                assert_eq!(
                    fast.best_prices(stock, side, 3),
                    simple.best_prices(stock, side, 3),
                    "{}",
                    at(index)
                );
            }
        }
    }
    seen
}

fn has(seen: &[Seen], wanted: impl Fn(&Refusal) -> bool) -> bool {
    seen.iter().any(|run| run.refusals.iter().any(&wanted))
}

/// Prices close together, so most orders trade, and people who can run out of cash and shares.
#[test]
fn same_when_most_orders_trade() {
    let seen: Vec<Seen> = (1..=5).map(|seed| compare(seed, 20_000, 100, 20)).collect();
    assert!(seen.iter().all(|run| run.trades > 0 && run.cancels > 0));
    assert!(has(&seen, |r| *r == Refusal::NotEnoughCash));
    assert!(has(&seen, |r| *r == Refusal::NotEnoughShares));
    assert!(has(&seen, |r| *r == Refusal::UnknownTrader));
    assert!(has(&seen, |r| *r == Refusal::UnknownStock));
    assert!(has(&seen, |r| *r == Refusal::NotYourOrder));
}

/// Prices far apart and rich traders, so orders pile up to the limit.
#[test]
fn same_when_most_orders_wait() {
    let seen: Vec<Seen> = (1..=5)
        .map(|seed| compare(seed, 1_000_000_000, 1_000_000, 5_000))
        .collect();
    assert!(seen.iter().all(|run| run.trades > 0 && run.cancels > 0));
    assert!(has(&seen, |r| *r == Refusal::TooManyOrders));
    assert!(has(&seen, |r| matches!(
        r,
        Refusal::WouldTradeWithYourself { .. }
    )));
}
