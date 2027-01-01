//! Web market, task 4: the engine thread. Run with `cargo test -p market-server --test engine`.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use exchange::market::{Market, Placed, TraderView};
use exchange::types::{Price, Quantity, Refusal, Side, StockId, TraderId};
use market_server::engine::{Engine, Prices, Reply, Request, run, start};
use tokio::sync::{broadcast, mpsc, oneshot, watch};

const A: StockId = StockId(0);
const B: StockId = StockId(1);

/// Sends one request and waits for its answer.
async fn ask<T>(engine: &Engine, request: impl FnOnce(Reply<T>) -> Request) -> T {
    let (reply, answer) = oneshot::channel();
    engine
        .requests
        .send(request(reply))
        .await
        .expect("engine is running");
    tokio::time::timeout(Duration::from_secs(5), answer)
        .await
        .expect("an answer within 5 seconds")
        .expect("the engine answers")
}

async fn join(engine: &Engine, name: &str) -> TraderId {
    let name = name.to_string();
    ask(engine, |reply| Request::Join { name, reply })
        .await
        .unwrap()
}

/// Places an order in stock A.
async fn place(
    engine: &Engine,
    trader: TraderId,
    side: Side,
    price: u64,
    quantity: u32,
) -> Result<Placed, Refusal> {
    ask(engine, |reply| Request::Place {
        trader,
        stock: A,
        side,
        price: Price(price),
        quantity: Quantity(quantity),
        reply,
    })
    .await
}

async fn view(engine: &Engine, trader: TraderId) -> TraderView {
    ask(engine, |reply| Request::View { trader, reply })
        .await
        .unwrap()
}

async fn watch(engine: &Engine, trader: TraderId) -> watch::Receiver<()> {
    ask(engine, |reply| Request::Watch { trader, reply }).await
}

/// Whether it was told since the last time this was asked.
fn told(watcher: &mut watch::Receiver<()>) -> bool {
    let told = watcher.has_changed().unwrap();
    watcher.mark_unchanged();
    told
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    since.as_millis() as u64
}

#[tokio::test]
async fn requests_get_replies() {
    let engine = start(Market::new(2));
    let ann = join(&engine, "Ann").await;
    let order = place(&engine, ann, Side::Buy, 10_000, 5)
        .await
        .unwrap()
        .order;
    assert_eq!(view(&engine, ann).await.orders[0].id, order);
    assert_eq!(
        ask(&engine, |reply| Request::Prices { reply }).await,
        [
            Prices {
                buys: vec![(Price(10_000), 5)],
                ..Prices::default()
            },
            Prices::default(),
        ]
    );
    let cancelled = ask(&engine, |reply| Request::Cancel {
        trader: ann,
        order,
        reply,
    })
    .await;
    assert_eq!(cancelled, Ok(Quantity(5)));
    assert_eq!(view(&engine, ann).await.orders, []);
}

#[tokio::test]
async fn both_sides_of_a_trade_are_told_and_nobody_else() {
    let engine = start(Market::new(2));
    let ann = join(&engine, "Ann").await;
    let bob = join(&engine, "Bob").await;
    let cat = join(&engine, "Cat").await;
    place(&engine, ann, Side::Sell, 10_000, 5).await.unwrap();

    let mut watchers = Vec::new();
    for trader in [ann, bob, cat] {
        watchers.push(watch(&engine, trader).await);
    }
    let mut anns_other_page = watch(&engine, ann).await;
    let mut trades = engine.updates.subscribe();
    let placed = place(&engine, bob, Side::Buy, 10_000, 5).await.unwrap();

    let told: Vec<bool> = watchers.iter_mut().map(told).collect();
    assert_eq!(told, [true, true, false]);
    assert!(anns_other_page.has_changed().unwrap());
    anns_other_page.mark_unchanged();
    assert_eq!(trades.try_recv().unwrap().trade, placed.trades[0]);
    assert!(trades.try_recv().is_err());
}

#[tokio::test]
async fn a_waiting_order_and_a_cancel_tell_their_owner() {
    let engine = start(Market::new(2));
    let ann = join(&engine, "Ann").await;
    let mut watcher = watch(&engine, ann).await;
    let order = place(&engine, ann, Side::Sell, 10_000, 5)
        .await
        .unwrap()
        .order;
    assert!(told(&mut watcher));
    ask(&engine, |reply| Request::Cancel {
        trader: ann,
        order,
        reply,
    })
    .await
    .unwrap();
    assert!(told(&mut watcher));
}

#[tokio::test]
async fn a_refused_order_tells_nobody() {
    let engine = start(Market::new(2));
    let ann = join(&engine, "Ann").await;
    let mut watcher = watch(&engine, ann).await;
    assert_eq!(
        place(&engine, ann, Side::Buy, 0, 5).await,
        Err(Refusal::ZeroPrice)
    );
    assert!(!told(&mut watcher));
}

#[tokio::test]
async fn news_has_the_newest_50_and_counts_all() {
    let mut market = Market::new(2);
    let ann = market.add_trader("Ann", 0, 200).unwrap();
    let bob = market.add_trader("Bob", 200, 0).unwrap();
    let engine = start(market);
    for _ in 0..60 {
        place(&engine, ann, Side::Sell, 1, 1).await.unwrap();
        place(&engine, bob, Side::Buy, 1, 1).await.unwrap();
    }
    for (after, expected) in [(0, 11..=60), (30, 31..=60), (58, 59..=60)] {
        let news = ask(&engine, |reply| Request::News { after, reply }).await;
        let numbers: Vec<u64> = news.trades.iter().map(|timed| timed.trade.number).collect();
        assert_eq!(numbers, expected.collect::<Vec<u64>>());
        assert_eq!(news.last_trade, 60);
        assert_eq!(news.prices[0].volume, 60);
    }
    let nothing_new = ask(&engine, |reply| Request::News { after: 60, reply }).await;
    assert_eq!(nothing_new.trades, []);
}

#[tokio::test]
async fn a_chart_has_one_point_a_second() {
    let mut market = Market::new(1);
    let ann = market.add_trader("Ann", 0, 10_000).unwrap();
    let bob = market.add_trader("Bob", 1_000_000, 0).unwrap();
    let engine = start(market);
    let first = now();
    for price in 1..=200 {
        place(&engine, ann, Side::Sell, price, 1).await.unwrap();
        place(&engine, bob, Side::Buy, price, 1).await.unwrap();
    }
    let seconds = (now() / 1_000 - first / 1_000 + 1) as usize;
    let chart = ask(&engine, |reply| Request::Chart { stock: A, reply })
        .await
        .unwrap();
    assert!((1..=seconds).contains(&chart.points.len()), "{chart:?}");
    assert_eq!(chart.points.last().unwrap().1, Price(200));
    assert_eq!(chart.trades.len(), 50);
    assert_eq!(chart.trades[49].trade.number, 200);

    let unknown = ask(&engine, |reply| Request::Chart { stock: B, reply }).await;
    assert_eq!(unknown, Err(Refusal::UnknownStock));
}

#[tokio::test]
async fn a_lost_reply_does_not_stop_the_engine() {
    let engine = start(Market::new(2));
    let ann = join(&engine, "Ann").await;
    let (reply, answer) = oneshot::channel();
    drop(answer);
    let request = Request::Place {
        trader: ann,
        stock: A,
        side: Side::Buy,
        price: Price(10_000),
        quantity: Quantity(5),
        reply,
    };
    engine.requests.send(request).await.unwrap();
    assert_eq!(view(&engine, ann).await.orders.len(), 1);
}

#[tokio::test]
async fn only_the_last_1000_trades_of_a_stock_are_kept() {
    let mut market = Market::new(2);
    let ann = market.add_trader("Ann", 0, 2_000).unwrap();
    let bob = market.add_trader("Bob", 2_000, 0).unwrap();
    let engine = start(market);
    for _ in 0..1_001 {
        place(&engine, ann, Side::Sell, 1, 1).await.unwrap();
        place(&engine, bob, Side::Buy, 1, 1).await.unwrap();
    }
    let trades = ask(&engine, |reply| Request::StockTrades { stock: A, reply })
        .await
        .unwrap();
    assert_eq!(trades.len(), 1_000);
    assert_eq!(
        (trades[0].trade.number, trades[999].trade.number),
        (2, 1_001)
    );
    let history = ask(&engine, |reply| Request::History { reply }).await;
    let recent = history.recent;
    assert_eq!(recent.len(), 50);
    assert_eq!(
        (recent[0].trade.number, recent[49].trade.number),
        (952, 1_001)
    );

    // The small line has few points, but always the newest.
    assert!((1..=60).contains(&history.lines[0].len()));
    assert_eq!(history.lines[0].last().unwrap().1, Price(1));
    assert_eq!(history.lines[1], []);

    let other = ask(&engine, |reply| Request::StockTrades { stock: B, reply }).await;
    assert_eq!(other, Ok(vec![]));
    let unknown = ask(&engine, |reply| Request::StockTrades {
        stock: StockId(2),
        reply,
    })
    .await;
    assert_eq!(unknown, Err(Refusal::UnknownStock));
}

#[tokio::test]
async fn trades_carry_the_time() {
    let engine = start(Market::new(1));
    let ann = join(&engine, "Ann").await;
    let bob = join(&engine, "Bob").await;
    let before = now();
    place(&engine, ann, Side::Sell, 100, 1).await.unwrap();
    place(&engine, bob, Side::Buy, 100, 1).await.unwrap();
    let history = ask(&engine, |reply| Request::History { reply }).await;
    assert!((before..=now()).contains(&history.recent[0].at));
}

#[tokio::test]
async fn prices_include_the_high_low_and_volume() {
    let engine = start(Market::new(2));
    let ann = join(&engine, "Ann").await;
    let bob = join(&engine, "Bob").await;
    for (price, quantity) in [(200, 1), (300, 2), (100, 3), (250, 4)] {
        place(&engine, ann, Side::Sell, price, quantity)
            .await
            .unwrap();
        place(&engine, bob, Side::Buy, price, quantity)
            .await
            .unwrap();
    }
    assert_eq!(
        ask(&engine, |reply| Request::Prices { reply }).await,
        [
            Prices {
                last: Some(Price(250)),
                high: Some(Price(300)),
                low: Some(Price(100)),
                volume: 10,
                ..Prices::default()
            },
            Prices::default(),
        ]
    );
}

#[test]
fn the_thread_ends_when_nobody_can_send() {
    let (sender, requests) = mpsc::channel(1);
    let (updates, _) = broadcast::channel(1);
    let thread = std::thread::spawn(move || run(Market::new(2), requests, updates));
    drop(sender);
    thread.join().expect("the thread ends normally");
}
