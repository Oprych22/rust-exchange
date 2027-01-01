//! Web market, task 6: the market maker. Run with `cargo test -p market-server --test market_maker`.

use std::time::Duration;

use exchange::market::Market;
use exchange::types::{Price, Quantity, Side, StockId, TraderId};
use market_server::engine::{Engine, Prices, Request, start};
use market_server::market_maker::{CASH, NAME, SHARES, offers, run};
use market_server::stocks::STOCKS;
use tokio::sync::watch;

const A: StockId = StockId(0);
const OPENING: Price = Price(10_000);

/// The prices offered on one side when it owns this many shares, nearest first.
fn prices(shares: u64, side: Side) -> Vec<u64> {
    offers(OPENING, shares)
        .into_iter()
        .filter(|offer| offer.0 == side)
        .map(|offer| offer.1.0)
        .collect()
}

#[test]
fn starts_around_the_starting_price() {
    assert_eq!(
        prices(10_000, Side::Buy),
        [9_995, 9_990, 9_985, 9_980, 9_975]
    );
    assert_eq!(
        prices(10_000, Side::Sell),
        [10_005, 10_010, 10_015, 10_020, 10_025]
    );
    assert!(
        offers(OPENING, 10_000)
            .iter()
            .all(|offer| offer.2 == Quantity(20))
    );
}

#[test]
fn selling_raises_its_prices() {
    // The nearest offers are 5p either side of the middle.
    let nearest = |shares| (prices(shares, Side::Buy)[0], prices(shares, Side::Sell)[0]);
    assert_eq!(nearest(9_980), (10_000, 10_010));
    assert_eq!(nearest(10_020), (9_990, 10_000));
}

#[test]
fn never_offers_below_a_penny() {
    // A middle price of 0.
    assert!(prices(50_000, Side::Buy).is_empty());
    assert_eq!(prices(50_000, Side::Sell), [5, 10, 15, 20, 25]);
    // A middle price of -15.
    assert_eq!(prices(50_060, Side::Sell), [5, 10]);
}

/// Repeatable random numbers.
struct Random(u64);

impl Random {
    /// From `low` to `high`, both included.
    fn between(&mut self, low: u64, high: u64) -> u64 {
        // xorshift64
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        low + self.0 % (high - low + 1)
    }
}

/// What `run` does after a trade, without the engine thread.
fn replace_offers(market: &mut Market, maker: TraderId, opening: Price) {
    for order in market.view(maker).unwrap().orders {
        market.cancel(maker, order.id).unwrap();
    }
    let shares = market.view(maker).unwrap().account.shares[0].free;
    for (side, price, quantity) in offers(opening, shares) {
        market.place(maker, A, side, price, quantity).unwrap();
    }
}

#[test]
fn round_trips_never_profit() {
    for seed in 1..=200 {
        let mut random = Random(seed);
        let opening = STOCKS[seed as usize % STOCKS.len()].opening;
        let mut market = Market::new(1);
        let maker = market
            .add_trader(NAME, CASH, random.between(9_000, 11_000))
            .unwrap();
        let ann = market.add_trader("Ann", 100_000_000, 1_000).unwrap();
        replace_offers(&mut market, maker, opening);

        // There and back: buy then sell, and on even seeds sell then buy.
        let total = random.between(1, 500);
        let there = if seed % 2 == 1 { Side::Buy } else { Side::Sell };
        let back = if seed % 2 == 1 { Side::Sell } else { Side::Buy };
        for side in [there, back] {
            // A limit that accepts any of the maker's prices.
            let limit = Price(if side == Side::Buy { 50_000 } else { 1 });
            let mut left = total;
            while left > 0 {
                let amount = random.between(1, left.min(100));
                market
                    .place(ann, A, side, limit, Quantity(amount as u32))
                    .unwrap();
                replace_offers(&mut market, maker, opening);
                left -= amount;
            }
        }

        let after = market.view(ann).unwrap();
        assert_eq!(after.orders, [], "seed {seed}: everything traded");
        assert_eq!(after.account.shares[0].free, 1_000, "seed {seed}");
        assert!(
            after.account.free_cash < 100_000_000,
            "seed {seed}: {total} shares made {}p",
            after.account.free_cash - 100_000_000
        );
    }
}

/// Starts an engine with a market maker, and one more trader to test it with.
fn market_with(cash: u64, shares: u64) -> (Engine, TraderId, watch::Sender<Vec<i64>>) {
    let mut market = Market::new(STOCKS.len());
    let maker = market.add_trader(NAME, cash, shares).unwrap();
    let ann = market.join("Ann").unwrap();
    let engine = start(market);
    let (moves, drift) = watch::channel(vec![0; STOCKS.len()]);
    tokio::spawn(run(engine.clone(), maker, drift));
    (engine, ann, moves)
}

/// Asks for the prices until they pass the test.
async fn prices_become(engine: &Engine, wanted: impl Fn(&[Prices]) -> bool) -> Vec<Prices> {
    let mut latest = None;
    for _ in 0..100 {
        let prices = engine.ask(|reply| Request::Prices { reply }).await.unwrap();
        if wanted(&prices) {
            return prices;
        }
        latest = Some(prices);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("not within a second; the last were {latest:?}");
}

fn complete(stocks: &[Prices]) -> bool {
    stocks
        .iter()
        .all(|prices| prices.buys.len() == 5 && prices.sells.len() == 5)
}

#[tokio::test]
async fn replaces_its_offers_after_a_trade() {
    let (engine, ann, _moves) = market_with(CASH, SHARES);
    let mut before = prices_become(&engine, complete).await;

    // One stock and then another, to show that it carries on after the first.
    for stock in [2, 5] {
        let offer = before[stock].sells[0].0;
        assert_eq!(offer, Price(STOCKS[stock].opening.0 + 5));
        engine
            .ask(|reply| Request::Place {
                trader: ann,
                stock: StockId(stock),
                side: Side::Buy,
                price: offer,
                quantity: Quantity(20),
                reply,
            })
            .await
            .unwrap()
            .unwrap();
        let after = prices_become(&engine, |stocks| {
            // For a moment the old and the new offers are both there, and a price they share has 40.
            let mut all = stocks[stock].buys.iter().chain(&stocks[stock].sells);
            complete(stocks)
                && stocks[stock].buys[0].0.0 == offer.0 - 5
                && all.all(|level| level.1 == 20)
        })
        .await;
        assert_eq!(after[stock].sells[0], (Price(offer.0 + 5), 20));
        // No other stock moved.
        for other in (0..STOCKS.len()).filter(|other| *other != stock) {
            assert_eq!(after[other], before[other], "stock {other}");
        }
        before = after;
    }
}

#[tokio::test]
async fn leaves_out_what_it_cannot_afford() {
    // 30 shares are enough for one offer of 20 in each stock, and 1,000p for no offer to buy.
    let (engine, _, _moves) = market_with(1_000, 30);
    let one_each = |stocks: &[Prices]| stocks.iter().all(|prices| prices.sells.len() == 1);
    prices_become(&engine, one_each).await;
    // Give it time to add any it should not.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let after = prices_become(&engine, |_| true).await;
    assert!(one_each(&after) && after.iter().all(|prices| prices.buys.is_empty()));
}

#[tokio::test]
async fn follows_the_drift() {
    let (engine, ann, moves) = market_with(CASH, SHARES);
    let before = prices_become(&engine, complete).await;

    // Up in one stock and down in another, and then again, to show that it keeps listening.
    for by in [7, 30] {
        moves.send_modify(|moved| (moved[2], moved[5]) = (by, -by));
        let after = prices_become(&engine, |stocks| {
            // `&&` stops at the first false, so `best` is never asked about an empty book.
            let best = |stock: usize| stocks[stock].buys[0].0.0 as i64;
            complete(stocks)
                && best(2) == before[2].buys[0].0.0 as i64 + by
                && best(5) == before[5].buys[0].0.0 as i64 - by
        })
        .await;
        assert_eq!(after[0], before[0], "the others stay");
    }

    // With nothing more to hear about the drift, it still answers trades.
    drop(moves);
    let offer = Price(before[0].sells[0].0.0);
    engine
        .ask(|reply| Request::Place {
            trader: ann,
            stock: A,
            side: Side::Buy,
            price: offer,
            quantity: Quantity(20),
            reply,
        })
        .await
        .unwrap()
        .unwrap();
    prices_become(&engine, |stocks| {
        complete(stocks) && stocks[0].sells[0].0.0 == offer.0 + 5
    })
    .await;
}

/// The first person to arrive should be able to afford a share of anything.
#[test]
fn every_stock_can_be_bought_and_has_its_own_code() {
    let codes: std::collections::HashSet<_> = STOCKS.iter().map(|stock| stock.code).collect();
    assert_eq!(codes.len(), STOCKS.len());
    for stock in &STOCKS {
        assert!(
            (1_000..=50_000).contains(&stock.opening.0),
            "{}",
            stock.code
        );
    }
}

/// It puts out its new offers before it takes back the old ones, so nobody finds an empty market in between.
#[tokio::test(flavor = "multi_thread")]
async fn a_moving_price_never_leaves_a_stock_bare() {
    let (engine, _, moves) = market_with(CASH, SHARES);
    prices_become(&engine, complete).await;
    for step in 1..=200 {
        let moved = step % 7;
        moves.send_modify(|all| all[0] = moved);
        let middle = OPENING.0 as i64 + moved;
        let wanted = [middle - 5, middle + 5].map(|pence| Some(Price(pence as u64)));
        // Without a rest between looks, or it would miss most gaps.
        let follows = async {
            loop {
                let stocks = engine.ask(|reply| Request::Prices { reply }).await.unwrap();
                let [buy, sell] = [&stocks[0].buys, &stocks[0].sells].map(|side| side.first());
                assert!(buy.is_some() && sell.is_some(), "bare at step {step}");
                if [buy, sell].map(|best| best.map(|level| level.0)) == wanted {
                    return;
                }
            }
        };
        let patience = Duration::from_secs(5);
        tokio::time::timeout(patience, follows)
            .await
            .expect("it follows the price");
    }
}
