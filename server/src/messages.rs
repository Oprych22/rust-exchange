//! The JSON that goes between the browser and the server. Each message has a `type`. Prices and cash are whole pence.
//!
//! These are separate from the engine's own types, so that the engine needs no outside library and nothing reaches a
//! browser by accident, such as who made a trade.

use exchange::market::{OpenOrder, TraderView};
use exchange::types::{Price, Refusal, Side};
use serde::{Deserialize, Serialize};

use crate::bots::Score;
use crate::crowd::Report;
use crate::engine::{Chart, History, News, Point, Prices, TimedTrade};
use crate::stocks::Stock;

/// `tag = "type"` picks the variant from the message's `type`. C#: `[JsonPolymorphic]` with a type discriminator.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FromBrowser {
    Join {
        name: String,
    },
    /// Joins with a made-up name, on the public copy.
    Start,
    Resume {
        secret: String,
    },
    Place {
        stock: usize,
        side: SideName,
        price: u64,
        quantity: u32,
    },
    Cancel {
        order: u64,
    },
    /// Asks for one stock's trades.
    Chart {
        stock: usize,
    },
    /// Turns the bots on or off. It has no answer of its own: every page hears `Bots` if that changed anything.
    Bots {
        on: bool,
    },
    /// Starts a stress test with this many traders, or stops it with 0. Every page hears `Stress`.
    Stress {
        traders: usize,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToBrowser {
    /// First on every connection. Everywhere else a stock is its place in this list, from 0.
    Stocks {
        stocks: Vec<StockLine>,
    },
    Joined {
        name: String,
        secret: String,
    },
    /// The secret is unknown, usually because the market restarted.
    JoinAgain,
    Placed {
        order: u64,
    },
    Cancelled {
        order: u64,
    },
    Account {
        free_cash: u64,
        held_cash: u64,
        shares: Vec<SharesLine>,
        orders: Vec<OrderLine>,
    },
    /// The latest trades in any stock, oldest first, and `[time, price]` points for each stock's small line.
    History {
        trades: Vec<TradeLine>,
        lines: Vec<Vec<(u64, u64)>>,
    },
    /// One stock's `[time, price]` points and latest trades, oldest first.
    Chart {
        stock: usize,
        points: Vec<(u64, u64)>,
        trades: Vec<TradeLine>,
    },
    /// Every stock's prices, and the trades of about the last second. A page may miss some news or hear of a trade twice, so
    /// it goes by the trades' numbers.
    News {
        time: u64,
        stocks: Vec<BookLine>,
        trades: Vec<TradeLine>,
    },
    /// Whether the bots are on, and how each is doing, best first.
    Bots {
        on: bool,
        scores: Vec<ScoreLine>,
    },
    /// The stress test: `traders` is 0 when it is off, and then the rest is about the last run. Waits are in microseconds.
    Stress {
        traders: usize,
        seconds_left: u64,
        requests: u64,
        trades: u64,
        typical: u64,
        slow: u64,
        line: Vec<u64>,
    },
    Refused {
        message: String,
    },
    /// The only message on a connection that there is no place for. Then it closes.
    Full {
        message: &'static str,
    },
    /// Sent every few seconds, so that the page can tell a quiet market from a dead connection.
    StillHere,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SideName {
    Buy,
    Sell,
}

#[derive(Debug, Serialize)]
pub struct StockLine {
    code: &'static str,
    name: &'static str,
    opening: u64,
}

#[derive(Debug, Serialize)]
pub struct SharesLine {
    free: u64,
    held: u64,
}

/// Each price comes with the quantity waiting at it, best price first.
#[derive(Debug, Serialize)]
pub struct BookLine {
    buys: Vec<(u64, u64)>,
    sells: Vec<(u64, u64)>,
    last: Option<u64>,
    high: Option<u64>,
    low: Option<u64>,
    volume: u64,
}

#[derive(Debug, Serialize)]
pub struct OrderLine {
    id: u64,
    stock: usize,
    side: SideName,
    price: u64,
    left: u32,
}

#[derive(Debug, Serialize)]
pub struct TradeLine {
    number: u64,
    stock: usize,
    price: u64,
    quantity: u32,
    /// Milliseconds since 1970.
    time: u64,
}

/// Pence. `ahead` is below zero for a bot that would have done better by doing nothing.
#[derive(Debug, Serialize)]
pub struct ScoreLine {
    name: &'static str,
    habit: &'static str,
    worth: u64,
    ahead: i64,
}

impl ToBrowser {
    pub fn refused(message: impl Into<String>) -> Self {
        Self::Refused {
            message: message.into(),
        }
    }
}

// `From` says how to turn one type into another. C#: a conversion operator.

impl From<SideName> for Side {
    fn from(side: SideName) -> Self {
        match side {
            SideName::Buy => Side::Buy,
            SideName::Sell => Side::Sell,
        }
    }
}

impl From<Side> for SideName {
    fn from(side: Side) -> Self {
        match side {
            Side::Buy => SideName::Buy,
            Side::Sell => SideName::Sell,
        }
    }
}

impl From<&OpenOrder> for OrderLine {
    fn from(order: &OpenOrder) -> Self {
        Self {
            id: order.id.0,
            stock: order.stock.0,
            side: order.side.into(),
            price: order.price.0,
            left: order.left.0,
        }
    }
}

impl From<&Stock> for StockLine {
    fn from(stock: &Stock) -> Self {
        Self {
            code: stock.code,
            name: stock.name,
            opening: stock.opening.0,
        }
    }
}

impl From<&Score> for ScoreLine {
    fn from(score: &Score) -> Self {
        Self {
            name: score.name,
            habit: score.habit,
            worth: score.worth,
            ahead: score.ahead,
        }
    }
}

impl From<&TimedTrade> for TradeLine {
    fn from(timed: &TimedTrade) -> Self {
        Self {
            number: timed.trade.number,
            stock: timed.trade.stock.0,
            price: timed.trade.price.0,
            quantity: timed.trade.quantity.0,
            time: timed.at,
        }
    }
}

impl From<&History> for ToBrowser {
    fn from(history: &History) -> Self {
        Self::History {
            trades: history.recent.iter().map(TradeLine::from).collect(),
            lines: history.lines.iter().map(|line| pence(line)).collect(),
        }
    }
}

impl From<&Report> for ToBrowser {
    fn from(report: &Report) -> Self {
        Self::Stress {
            traders: report.size,
            seconds_left: report.seconds_left,
            requests: report.requests,
            trades: report.trades,
            typical: report.typical,
            slow: report.slow,
            line: report.line.clone(),
        }
    }
}

impl From<&News> for ToBrowser {
    fn from(news: &News) -> Self {
        Self::News {
            time: news.at,
            stocks: news.prices.iter().map(BookLine::from).collect(),
            trades: news.trades.iter().map(TradeLine::from).collect(),
        }
    }
}

impl ToBrowser {
    pub fn chart(stock: usize, chart: &Chart) -> Self {
        Self::Chart {
            stock,
            points: pence(&chart.points),
            trades: chart.trades.iter().map(TradeLine::from).collect(),
        }
    }
}

fn pence(points: &[Point]) -> Vec<(u64, u64)> {
    points.iter().map(|(at, price)| (*at, price.0)).collect()
}

impl From<&TraderView> for ToBrowser {
    fn from(view: &TraderView) -> Self {
        Self::Account {
            free_cash: view.account.free_cash,
            held_cash: view.account.held_cash,
            shares: view
                .account
                .shares
                .iter()
                .map(|own| SharesLine {
                    free: own.free,
                    held: own.held,
                })
                .collect(),
            orders: view.orders.iter().map(OrderLine::from).collect(),
        }
    }
}

impl From<&Prices> for BookLine {
    fn from(prices: &Prices) -> Self {
        let pence = |side: &[(Price, u64)]| {
            side.iter()
                .map(|(price, total)| (price.0, *total))
                .collect()
        };
        Self {
            buys: pence(&prices.buys),
            sells: pence(&prices.sells),
            last: prices.last.map(|price| price.0),
            high: prices.high.map(|price| price.0),
            low: prices.low.map(|price| price.0),
            volume: prices.volume,
        }
    }
}

impl From<Refusal> for ToBrowser {
    fn from(refusal: Refusal) -> Self {
        // No `_` arm, so a new refusal does not compile until it has a sentence here.
        Self::refused(match refusal {
            Refusal::ZeroPrice => "The price must be at least 1p.",
            Refusal::ZeroQuantity => "The quantity must be at least 1.",
            Refusal::TooLarge => "That order is too large.",
            Refusal::NotEnoughCash => "You do not have enough free cash for that.",
            Refusal::NotEnoughShares => "You do not have enough free shares for that.",
            Refusal::TooManyOrders => {
                "You have 50 orders waiting in this stock, the most allowed. Cancel one first."
            }
            Refusal::WouldTradeWithYourself { order } => {
                return Self::refused(format!(
                    "That would trade with your own waiting order, number {}. Cancel that one first.",
                    order.0
                ));
            }
            Refusal::NotYourOrder => "That order is not one of your waiting orders.",
            Refusal::BadName => "A name needs 2 to 20 characters.",
            Refusal::NameTaken => "Someone already has that name.",
            Refusal::MarketFull => "The market is full.",
            Refusal::UnknownTrader => "The market does not know you. Join again.",
            Refusal::UnknownStock => "There is no such stock.",
        })
    }
}
