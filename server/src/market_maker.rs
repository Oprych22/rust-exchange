//! The market maker: a trader that always offers to buy and to sell, so that nobody finds an empty market.
//!
//! It follows the same rules as people and uses the same channel. Its prices depend on how many shares of that stock it
//! owns, so traders move the price. While the bots are on, `drift` moves it too.

use std::collections::BTreeSet;

use exchange::types::{Price, Quantity, Side, StockId, TraderId};
use tokio::sync::broadcast::Receiver;
use tokio::sync::broadcast::error::{RecvError, TryRecvError};
use tokio::sync::watch;

use crate::engine::{Engine, Request, TimedTrade};
use crate::stocks::STOCKS;

pub const NAME: &str = "Market maker";
/// For all stocks together.
pub const CASH: u64 = 100_000_000;
/// Of each stock.
pub const SHARES: u64 = 10_000;

// These belong together. Selling one whole offer moves the middle price by OFFER_SIZE / SHARES_PER_PENNY = 5p, which is
// also STEP. If the price moved further than that, buying and selling straight back would make a profit.
// `round_trips_never_profit` checks it.
const SHARES_PER_PENNY: i64 = 4;
const STEP: i64 = 5;
const OFFER_SIZE: u32 = 20;
const OFFERS_PER_SIDE: i64 = 5;

/// What to offer in a stock when the market maker owns `shares` of it, nearest to the middle price first. `start` is the
/// middle price while it owns as many as at the beginning.
pub fn offers(start: Price, shares: u64) -> Vec<(Side, Price, Quantity)> {
    let sold = SHARES as i64 - shares as i64;
    // `div_euclid` rounds down below zero too, where `/` would round towards zero.
    let middle = start.0 as i64 + sold.div_euclid(SHARES_PER_PENNY);

    (1..=OFFERS_PER_SIDE)
        .flat_map(|step| {
            [
                (Side::Buy, middle - step * STEP),
                (Side::Sell, middle + step * STEP),
            ]
        })
        .filter(|(_, price)| *price >= 1)
        .map(|(side, price)| (side, Price(price as u64), Quantity(OFFER_SIZE)))
        .collect()
}

/// Keeps its offers up to date in every stock until the engine stops. `drift` is how many pence to add to each stock's
/// opening price.
pub async fn run(engine: Engine, trader: TraderId, mut drift: watch::Receiver<Vec<i64>>) {
    // Listening starts before the first offer, so a trade during `replace_offers` is still there to be heard after it.
    let mut updates = engine.updates.subscribe();
    let mut stale = every_stock();
    let mut moved = drift.borrow_and_update().clone();
    loop {
        for stock in stale {
            let start = STOCKS[stock].opening.0.saturating_add_signed(moved[stock]);
            if replace_offers(&engine, trader, StockId(stock), Price(start))
                .await
                .is_none()
            {
                return;
            }
        }
        // Whichever comes first. Dropping the other wait loses nothing: `traded_stocks` only waits while it has heard
        // of no trades.
        tokio::select! {
            traded = traded_stocks(&mut updates, trader) => match traded {
                Some(stocks) => stale = stocks,
                None => return,
            },
            // If the drift has ended for good this does not match, and only the other wait is left.
            Ok(()) = drift.changed() => {
                let now = drift.borrow_and_update().clone();
                stale = (0..now.len()).filter(|stock| now[*stock] != moved[*stock]).collect();
                moved = now;
            }
        }
    }
}

/// Puts out the new offers before taking back the old ones, so that there is always a price. `None` if the engine has
/// stopped.
async fn replace_offers(
    engine: &Engine,
    trader: TraderId,
    stock: StockId,
    start: Price,
) -> Option<()> {
    let view = engine
        .ask(|reply| Request::View { trader, reply })
        .await??;
    let own = view.account.shares[stock.0];
    let wanted = offers(start, own.free + own.held);
    let refused = place(engine, trader, stock, wanted).await?;

    for order in view.orders.iter().filter(|order| order.stock == stock) {
        // A refusal means that it traded in the meantime. The next view shows that.
        let _ = engine
            .ask(|reply| Request::Cancel {
                trader,
                order: order.id,
                reply,
            })
            .await?;
    }

    // After a big move the new offers would have traded with the old ones, and when it is short of cash or shares the old
    // ones had them. Neither is in the way now. One refused again is one it cannot afford.
    place(engine, trader, stock, refused).await?;
    Some(())
}

/// Returns the offers that were refused. `None` if the engine has stopped.
async fn place(
    engine: &Engine,
    trader: TraderId,
    stock: StockId,
    offers: Vec<(Side, Price, Quantity)>,
) -> Option<Vec<(Side, Price, Quantity)>> {
    let mut refused = Vec::new();
    for (side, price, quantity) in offers {
        let placed = engine
            .ask(|reply| Request::Place {
                trader,
                stock,
                side,
                price,
                quantity,
                reply,
            })
            .await?;
        if placed.is_err() {
            refused.push((side, price, quantity));
        }
    }
    Some(refused)
}

/// Waits until it has traded, then adds whatever else has already been heard: one new set of offers in each stock covers
/// it all. `None` if the engine has stopped.
async fn traded_stocks(
    updates: &mut Receiver<TimedTrade>,
    trader: TraderId,
) -> Option<BTreeSet<usize>> {
    let mut stocks = BTreeSet::new();
    loop {
        let update = if stocks.is_empty() {
            updates.recv().await
        } else {
            match updates.try_recv() {
                Ok(update) => Ok(update),
                Err(TryRecvError::Empty) => return Some(stocks),
                Err(TryRecvError::Lagged(missed)) => Err(RecvError::Lagged(missed)),
                Err(TryRecvError::Closed) => Err(RecvError::Closed),
            }
        };
        match update {
            Ok(timed) => {
                if [timed.trade.buyer, timed.trade.seller].contains(&trader) {
                    stocks.insert(timed.trade.stock.0);
                }
            }
            // It missed some updates, and its own trades in any stock may be among them.
            Err(RecvError::Lagged(_)) => stocks = every_stock(),
            Err(RecvError::Closed) => return None,
        }
    }
}

fn every_stock() -> BTreeSet<usize> {
    (0..STOCKS.len()).collect()
}
