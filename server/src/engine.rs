//! The one thread that owns the market. Everyone else sends it requests through a channel.

use std::collections::{HashMap, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

use exchange::market::{Market, Placed, Trade, TraderView};
use exchange::types::{OrderId, Price, Quantity, Refusal, Side, StockId, TraderId};
use tokio::sync::{broadcast, mpsc, oneshot, watch};

/// Requests waiting for the engine.
pub const REQUESTS_WAITING: usize = 1_024;
/// Trades the market maker may fall behind by. After that it looks at every stock again.
const UPDATES_KEPT: usize = 1_024;
/// Of each stock, for the bots.
const TRADES_KEPT: usize = 1_000;
/// The most trades a page is sent at once, however many there were.
const RECENT_TRADES: usize = 50;
/// In a small line on the market screen.
const LINE_POINTS: usize = 60;
/// How far back a small line goes, in milliseconds.
const LINE_TIME: u64 = 60 * 60 * 1_000;
const PRICES_SHOWN: usize = 10;
/// Of each stock, for its chart. There is one a second at most, so this is an hour or more.
const POINTS_KEPT: usize = 3_600;

/// Carries one answer back to whoever asked. C#: a `TaskCompletionSource<T>`.
pub type Reply<T> = oneshot::Sender<T>;

#[derive(Debug)]
pub enum Request {
    Join {
        name: String,
        reply: Reply<Result<TraderId, Refusal>>,
    },
    /// Adds a trader who is not a person, with any start.
    Add {
        name: String,
        cash: u64,
        shares: u64,
        reply: Reply<Result<TraderId, Refusal>>,
    },
    Place {
        trader: TraderId,
        stock: StockId,
        side: Side,
        price: Price,
        quantity: Quantity,
        reply: Reply<Result<Placed, Refusal>>,
    },
    Cancel {
        trader: TraderId,
        order: OrderId,
        reply: Reply<Result<Quantity, Refusal>>,
    },
    View {
        trader: TraderId,
        reply: Reply<Option<TraderView>>,
    },
    /// Every stock's, in order.
    Prices { reply: Reply<Vec<Prices>> },
    /// What a page needs when it opens.
    History { reply: Reply<History> },
    /// What has happened since the trade with this number.
    News { after: u64, reply: Reply<News> },
    /// What a stock's page needs when it opens.
    Chart {
        stock: StockId,
        reply: Reply<Result<Chart, Refusal>>,
    },
    /// Returns something that changes each time this trader's account does.
    Watch {
        trader: TraderId,
        reply: Reply<watch::Receiver<()>>,
    },
    /// The last 1,000 in one stock, oldest first.
    StockTrades {
        stock: StockId,
        reply: Reply<Result<Vec<TimedTrade>, Refusal>>,
    },
}

/// One stock's prices.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Prices {
    /// Best first, with the quantity waiting at each.
    pub buys: Vec<(Price, u64)>,
    pub sells: Vec<(Price, u64)>,
    // These three are `None` until the first trade.
    pub last: Option<Price>,
    pub high: Option<Price>,
    pub low: Option<Price>,
    /// Shares traded since the market opened.
    pub volume: u64,
}

/// A trade and when it happened, in milliseconds since 1970, which is how JavaScript counts.
#[derive(Debug, Clone, PartialEq)]
pub struct TimedTrade {
    pub trade: Trade,
    pub at: u64,
}

/// Both parts are taken at the same moment, so a page can carry on from there without missing or repeating a trade.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct History {
    /// The last 50 trades in any stock, oldest first.
    pub recent: Vec<TimedTrade>,
    /// For each stock, up to 60 points from the last hour, enough to draw a small line. Oldest first.
    pub lines: Vec<Vec<Point>>,
}

/// When, and the price then. A stock gets one for each second in which it trades: the last price in that second.
pub type Point = (u64, Price);

#[derive(Debug, Clone, PartialEq, Default)]
pub struct News {
    /// Every stock's, in order.
    pub prices: Vec<Prices>,
    /// The newest 50 at most, oldest first.
    pub trades: Vec<TimedTrade>,
    /// The number of the last trade, which is also how many there have been.
    pub last_trade: u64,
    pub at: u64,
}

/// Both oldest first.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Chart {
    pub points: Vec<Point>,
    /// The last 50.
    pub trades: Vec<TimedTrade>,
}

/// The two ends other code uses to talk to the engine thread. Cloning it copies the ends, not the engine.
#[derive(Clone)]
pub struct Engine {
    pub requests: mpsc::Sender<Request>,
    /// Every trade, for the market maker. Pages ask for `News` instead, or each trade would be work for each page.
    pub updates: broadcast::Sender<TimedTrade>,
}

impl Engine {
    /// Sends one request and waits for its answer. If the channel is full it waits for space, so this is for the
    /// server's own requests; a person's should be told that the market is busy. `None` if the engine has stopped.
    pub async fn ask<T>(&self, request: impl FnOnce(Reply<T>) -> Request) -> Option<T> {
        let (reply, answer) = oneshot::channel();
        self.requests.send(request(reply)).await.ok()?;
        answer.await.ok()
    }
}

/// Gives the market to a new thread and returns the way to reach it.
pub fn start(market: Market) -> Engine {
    let (requests, incoming) = mpsc::channel(REQUESTS_WAITING);
    let (updates, _) = broadcast::channel(UPDATES_KEPT);

    let engine = Engine {
        requests,
        updates: updates.clone(),
    };
    // `move` hands over the market for good. Nothing else can reach it now, which is why it needs no lock.
    std::thread::Builder::new()
        .name("engine".to_string())
        .spawn(move || run(market, incoming, updates))
        .expect("the system can start a thread");
    engine
}

/// Answers requests one at a time, in the order they arrive, until every sender is gone.
pub fn run(
    mut market: Market,
    mut requests: mpsc::Receiver<Request>,
    updates: broadcast::Sender<TimedTrade>,
) {
    // Only for traders with a page open, or who had one.
    let mut watchers = Watchers::new();
    let mut record = Record::new(market.stock_count());

    // An ordinary thread, so it may block while it waits. Async code must not.
    //
    // Every send below ignores a failure with `let _`: it only means that the browser has gone, or nobody is
    // listening. Neither may stop the market.
    while let Some(request) = requests.blocking_recv() {
        match request {
            Request::Join { name, reply } => {
                let _ = reply.send(market.join(&name));
            }
            Request::Add {
                name,
                cash,
                shares,
                reply,
            } => {
                let _ = reply.send(market.add_trader(&name, cash, shares));
            }
            Request::Place {
                trader,
                stock,
                side,
                price,
                quantity,
                reply,
            } => {
                let result = market.place(trader, stock, side, price, quantity);
                if let Ok(placed) = &result {
                    announce(trader, &placed.trades, &mut record, &updates, &watchers);
                }
                let _ = reply.send(result);
            }
            Request::Cancel {
                trader,
                order,
                reply,
            } => {
                let result = market.cancel(trader, order);
                if result.is_ok() {
                    tell(&watchers, trader);
                }
                let _ = reply.send(result);
            }
            Request::View { trader, reply } => {
                let _ = reply.send(market.view(trader));
            }
            Request::Prices { reply } => {
                let _ = reply.send(record.prices(&market));
            }
            Request::History { reply } => {
                let _ = reply.send(record.history(now()));
            }
            Request::News { after, reply } => {
                let _ = reply.send(record.news(after, &market));
            }
            Request::Chart { stock, reply } => {
                let chart = record.stocks.get(stock.0).map(StockRecord::chart);
                let _ = reply.send(chart.ok_or(Refusal::UnknownStock));
            }
            Request::Watch { trader, reply } => {
                let watcher = watchers
                    .entry(trader)
                    .or_insert_with(|| watch::channel(()).0);
                let _ = reply.send(watcher.subscribe());
            }
            Request::StockTrades { stock, reply } => {
                let trades = record
                    .stocks
                    .get(stock.0)
                    .map(|stock| stock.trades.iter().cloned().collect())
                    .ok_or(Refusal::UnknownStock);
                let _ = reply.send(trades);
            }
        }
    }
}

/// What has traded so far. The market itself only remembers each stock's last price.
struct Record {
    recent: VecDeque<TimedTrade>,
    last_trade: u64,
    /// The place in the list is the `StockId`.
    stocks: Vec<StockRecord>,
}

#[derive(Default)]
struct StockRecord {
    trades: VecDeque<TimedTrade>,
    points: VecDeque<Point>,
    high: Option<Price>,
    low: Option<Price>,
    volume: u64,
}

impl Record {
    fn new(stocks: usize) -> Self {
        Self {
            recent: VecDeque::new(),
            last_trade: 0,
            stocks: std::iter::repeat_with(StockRecord::default)
                .take(stocks)
                .collect(),
        }
    }

    fn add(&mut self, timed: &TimedTrade) {
        let price = timed.trade.price;
        let stock = &mut self.stocks[timed.trade.stock.0];
        stock.high = Some(stock.high.map_or(price, |high| high.max(price)));
        stock.low = Some(stock.low.map_or(price, |low| low.min(price)));
        stock.volume += u64::from(timed.trade.quantity.0);
        match stock.points.back_mut() {
            Some(last) if last.0 / 1_000 == timed.at / 1_000 => *last = (timed.at, price),
            _ => push_within(&mut stock.points, (timed.at, price), POINTS_KEPT),
        }
        self.last_trade = timed.trade.number;
        push_within(&mut stock.trades, timed.clone(), TRADES_KEPT);
        push_within(&mut self.recent, timed.clone(), RECENT_TRADES);
    }

    fn history(&self, now: u64) -> History {
        History {
            recent: self.recent.iter().cloned().collect(),
            lines: self
                .stocks
                .iter()
                .map(|stock| line(&stock.points, now))
                .collect(),
        }
    }

    fn news(&self, after: u64, market: &Market) -> News {
        let new = self
            .recent
            .partition_point(|timed| timed.trade.number <= after);
        News {
            prices: self.prices(market),
            trades: self.recent.range(new..).cloned().collect(),
            last_trade: self.last_trade,
            at: now(),
        }
    }

    fn prices(&self, market: &Market) -> Vec<Prices> {
        self.stocks
            .iter()
            .enumerate()
            .map(|(number, stock)| {
                let id = StockId(number);
                Prices {
                    buys: market.best_prices(id, Side::Buy, PRICES_SHOWN),
                    sells: market.best_prices(id, Side::Sell, PRICES_SHOWN),
                    last: market.last_price(id),
                    high: stock.high,
                    low: stock.low,
                    volume: stock.volume,
                }
            })
            .collect()
    }
}

impl StockRecord {
    fn chart(&self) -> Chart {
        let first = self.trades.len().saturating_sub(RECENT_TRADES);
        Chart {
            points: self.points.iter().copied().collect(),
            trades: self.trades.range(first..).cloned().collect(),
        }
    }
}

/// Picks evenly spread points from the last hour, always with the newest one.
fn line(points: &VecDeque<Point>, now: u64) -> Vec<Point> {
    let from = now.saturating_sub(LINE_TIME);
    // One earlier point as well, because its price still stood when the hour began.
    let first = points
        .partition_point(|point| point.0 < from)
        .saturating_sub(1);
    let step = (points.len() - first).div_ceil(LINE_POINTS).max(1);
    // Counted from the newest, so that it is never the one left out.
    let mut line: Vec<Point> = points.range(first..).rev().step_by(step).copied().collect();
    line.reverse();
    line
}

/// Adds to the end, dropping the oldest if there would be more than `most`.
fn push_within<T>(list: &mut VecDeque<T>, item: T, most: usize) {
    if list.len() == most {
        list.pop_front();
    }
    list.push_back(item);
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// Records and sends an order's trades, and tells everyone whose account they changed.
fn announce(
    taker: TraderId,
    trades: &[Trade],
    record: &mut Record,
    updates: &broadcast::Sender<TimedTrade>,
    watchers: &Watchers,
) {
    // All of one order's trades happen at the same moment.
    let at = now();
    for trade in trades {
        let timed = TimedTrade {
            trade: trade.clone(),
            at,
        };
        record.add(&timed);
        let _ = updates.send(timed);

        tell(watchers, trade.buyer);
        tell(watchers, trade.seller);
    }
    // For an order that did not trade.
    tell(watchers, taker);
}

type Watchers = HashMap<TraderId, watch::Sender<()>>;

/// Telling someone several times before they look is the same as telling them once.
fn tell(watchers: &Watchers, trader: TraderId) {
    if let Some(watcher) = watchers.get(&trader) {
        watcher.send_replace(());
    }
}
