//! The stress traders. Run with `cargo test -p market-server --test crowd`.

use std::time::Duration;

use exchange::market::{Market, STARTING_CASH, STARTING_SHARES, TraderView};
use exchange::types::{Quantity, Side, StockId, TraderId};
use market_server::crowd::{self, Report};
use market_server::engine::{Engine, Request, start};
use market_server::stocks::STOCKS;
use tokio::sync::{oneshot, watch};
use tokio::time::timeout;

const LONG: Duration = Duration::from_secs(60);

struct Stage {
    engine: Engine,
    size: watch::Sender<usize>,
    report: watch::Receiver<Report>,
}

fn set_up(market: Market, longest: Duration) -> Stage {
    let engine = start(market);
    let (size, _) = watch::channel(0);
    let (send_report, report) = watch::channel(Report::default());
    tokio::spawn(crowd::run(
        engine.clone(),
        size.clone(),
        send_report,
        longest,
    ));
    Stage {
        engine,
        size,
        report,
    }
}

impl Stage {
    async fn reports(&mut self, wanted: impl Fn(&Report) -> bool) -> Report {
        timeout(Duration::from_secs(15), self.report.wait_for(wanted))
            .await
            .expect("a report in time")
            .unwrap()
            .clone()
    }

    /// Lets this many trade until there is something to report.
    async fn runs(&mut self, size: usize) -> Report {
        self.size.send_replace(size);
        self.reports(|report| report.size == size && report.trades > 0)
            .await
    }

    async fn stops(&mut self) {
        self.size.send_replace(0);
        self.reports(|report| report.size == 0).await;
    }

    /// Everyone in the market: ids count up from 1.
    async fn everyone(&self) -> Vec<TraderView> {
        let mut everyone = Vec::new();
        for number in 1.. {
            let trader = TraderId(number);
            match self
                .engine
                .ask(|reply| Request::View { trader, reply })
                .await
                .unwrap()
            {
                Some(view) => everyone.push(view),
                None => break,
            }
        }
        everyone
    }
}

fn totals(everyone: &[TraderView]) -> (u64, Vec<u64>) {
    let cash = everyone
        .iter()
        .map(|view| view.account.free_cash + view.account.held_cash)
        .sum();
    let shares = (0..STOCKS.len())
        .map(|stock| {
            let own = everyone.iter().map(|view| view.account.shares[stock]);
            own.map(|own| own.free + own.held).sum()
        })
        .collect();
    (cash, shares)
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_leaves_no_orders_and_the_totals_as_they_were() {
    let mut stage = set_up(Market::new(STOCKS.len()), LONG);
    let report = stage.runs(100).await;
    assert!(report.requests > report.trades / 5, "{report:?}");
    assert!(
        0 < report.typical && report.typical <= report.slow,
        "{report:?}"
    );
    assert!((1..=60).contains(&report.seconds_left));
    assert_eq!(report.line, [report.requests]);
    stage.stops().await;

    let everyone = stage.everyone().await;
    assert_eq!(everyone.len(), 100);
    assert!(everyone.iter().all(|view| view.orders.is_empty()));
    let (cash, shares) = totals(&everyone);
    assert_eq!(cash, 100 * crowd::CASH);
    assert_eq!(shares, vec![100 * crowd::SHARES; STOCKS.len()]);

    // Prices stay between half and one and a half times the opening.
    let prices = stage.engine.ask(|reply| Request::Prices { reply }).await;
    for (prices, stock) in prices.unwrap().iter().zip(&STOCKS) {
        assert!(prices.low.unwrap().0 >= stock.opening.0 / 2);
        assert!(prices.high.unwrap().0 <= stock.opening.0 * 3 / 2);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn it_stops_by_itself() {
    let mut stage = set_up(Market::new(STOCKS.len()), Duration::from_millis(1_500));
    stage.runs(100).await;
    stage.reports(|report| report.size == 0).await;
    assert_eq!(*stage.size.borrow(), 0);
    let everyone = stage.everyone().await;
    assert!(everyone.iter().all(|view| view.orders.is_empty()));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_already_taken_does_not_stop_it() {
    let mut market = Market::new(STOCKS.len());
    market.join("crowd 1").unwrap();
    market.join("Crowd 7").unwrap();
    let mut stage = set_up(market, LONG);
    stage.runs(100).await;
    stage.stops().await;
    assert_eq!(stage.everyone().await.len(), 102);
}

#[tokio::test(flavor = "multi_thread")]
async fn changing_size_quickly_ends_as_asked() {
    let mut stage = set_up(Market::new(STOCKS.len()), LONG);
    for size in [1_000, 100, 0, 1_000, 0, 100] {
        stage.size.send_replace(size);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    stage.runs(100).await;
    stage.stops().await;
    let everyone = stage.everyone().await;
    // Those already in the market are used again.
    assert!(everyone.len() <= 1_000, "{}", everyone.len());
    assert!(everyone.iter().all(|view| view.orders.is_empty()));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_can_trade_meanwhile() {
    let mut stage = set_up(Market::new(STOCKS.len()), LONG);
    let ask = stage.engine.ask(|reply| Request::Join {
        name: "Ann".to_string(),
        reply,
    });
    let ann = ask.await.unwrap().unwrap();
    stage.runs(10_000).await;

    for _ in 0..200 {
        let (reply, answer) = oneshot::channel();
        // As a page does it: if there is no room at once, the person is told that the market is busy.
        let sent = stage.engine.requests.try_send(Request::Place {
            trader: ann,
            stock: StockId(0),
            side: Side::Buy,
            price: exchange::types::Price(1),
            quantity: Quantity(1),
            reply,
        });
        assert!(sent.is_ok(), "the market is busy");
        let placed = timeout(Duration::from_secs(1), answer).await;
        let order = placed
            .expect("an answer within a second")
            .unwrap()
            .unwrap()
            .order;
        let cancelled = stage.engine.ask(|reply| Request::Cancel {
            trader: ann,
            order,
            reply,
        });
        cancelled.await.unwrap().unwrap();
    }
    let view = stage
        .engine
        .ask(|reply| Request::View { trader: ann, reply });
    let account = view.await.unwrap().unwrap().account;
    assert_eq!(account.free_cash, STARTING_CASH);
    assert_eq!(account.shares[0].free, STARTING_SHARES);
    stage.stops().await;
}
