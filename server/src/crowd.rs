//! The stress test: a crowd of made-up traders that trade as fast as the market answers.
//!
//! They are inside the server, so this tests the market and not people's connections; `time_web` tests those. A few tasks
//! act for all of them, over the same channel as everyone else and under the same rules.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use exchange::generator::Random;
use exchange::market::Placed;
use exchange::types::{OrderId, Price, Quantity, Refusal, Side, StockId, TraderId};
use tokio::sync::{oneshot, watch};
use tokio::task::JoinSet;
use tokio::time::{Instant, MissedTickBehavior};

use crate::engine::{Engine, REQUESTS_WAITING, Request};
use crate::stocks::STOCKS;

/// The sizes the page offers.
pub const SIZES: [usize; 3] = [100, 1_000, 10_000];
/// It stops by itself, because the server has other work too.
pub const LONGEST: Duration = Duration::from_secs(5 * 60);
/// So much of both that nobody runs out.
pub const CASH: u64 = 1_000_000_000_000;
pub const SHARES: u64 = 1_000_000_000;

/// More would take processor cores from the engine and the pages, and one engine thread cannot use more anyway.
const TASKS: usize = 2;
/// Requests each task has on their way. Together that is half the channel, so there is always room for a person's order.
const WINDOW: usize = REQUESTS_WAITING / 2 / TASKS;
/// How many waiting orders a trader keeps before cancelling the oldest.
const ORDERS_KEPT: usize = 5;
/// Pence either side of the current price.
const SPREAD: u64 = 20;
const PRICES_EVERY: Duration = Duration::from_millis(100);
const LINE_SECONDS: usize = 60;

/// The web server's ends of the two channels.
#[derive(Clone)]
pub struct Controls {
    /// How many traders, or 0 for off.
    pub size: watch::Sender<usize>,
    pub report: watch::Receiver<Report>,
}

/// How the last second went. After the crowd stops, `size` is 0 and the rest is from its last second.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Report {
    pub size: usize,
    pub seconds_left: u64,
    /// Answered, whether the answer was yes or no.
    pub requests: u64,
    pub trades: u64,
    /// Microseconds from sending a request to having its answer: half took less, and 1 in 100 took more than `slow`.
    pub typical: u64,
    pub slow: u64,
    /// Requests in each of the last 60 seconds, oldest first.
    pub line: Vec<u64>,
}

/// Runs a crowd whenever `size` is not 0. Ends only if the engine does.
pub async fn run(
    engine: Engine,
    size: watch::Sender<usize>,
    report: watch::Sender<Report>,
    longest: Duration,
) {
    let mut asked = size.subscribe();
    let mut traders = Vec::new();
    loop {
        let Ok(wanted) = asked.wait_for(|size| *size > 0).await.map(|size| *size) else {
            return;
        };
        if add_traders(&engine, &mut traders, wanted).await.is_none() {
            return;
        }

        let counts = Arc::new(Mutex::new(Counts::default()));
        let (stop, stopping) = watch::channel(false);
        let mut tasks = JoinSet::new();
        for (number, share) in traders[..wanted].chunks(wanted.div_ceil(TASKS)).enumerate() {
            let task = Task {
                engine: engine.clone(),
                members: share.iter().map(|trader| Member::new(*trader)).collect(),
                random: Random::new(number as u64 + 1),
                counts: Counts::default(),
            };
            tasks.spawn(task.run(stopping.clone(), counts.clone()));
        }

        let end = Instant::now() + longest;
        let mut now = Report {
            size: wanted,
            seconds_left: longest.as_secs(),
            ..Report::default()
        };
        report.send_replace(now.clone());
        let mut seconds = tokio::time::interval_at(
            Instant::now() + Duration::from_secs(1),
            Duration::from_secs(1),
        );
        seconds.set_missed_tick_behavior(MissedTickBehavior::Delay);
        // Until someone asks for another size, or the time is up.
        while *asked.borrow() == wanted && Instant::now() < end {
            tokio::select! {
                changed = asked.changed() => if changed.is_err() { return },
                () = tokio::time::sleep_until(end) => {}
                // A task only ends by itself if the engine has stopped.
                _ = tasks.join_next() => return,
                _ = seconds.tick() => {
                    let second = std::mem::take(&mut *counts.lock().expect("no task panics while counting"));
                    second.fill(&mut now);
                    now.seconds_left = (end - Instant::now()).as_secs();
                    report.send_replace(now.clone());
                }
            }
        }

        stop.send_replace(true);
        while tasks.join_next().await.is_some() {}
        if Instant::now() >= end {
            // Unless someone has just asked for another size.
            size.send_if_modified(|size| {
                let still_on = *size == wanted;
                if still_on {
                    *size = 0;
                }
                still_on
            });
        }
        now.size = 0;
        now.seconds_left = 0;
        report.send_replace(now);
    }
}

/// Adds traders until there are this many. Those from earlier runs are used again. `None` if the engine has stopped.
async fn add_traders(engine: &Engine, traders: &mut Vec<TraderId>, wanted: usize) -> Option<()> {
    let mut number = traders.len();
    while traders.len() < wanted {
        number += 1;
        let added = engine.ask(|reply| Request::Add {
            name: format!("Crowd {number}"),
            cash: CASH,
            shares: SHARES,
            reply,
        });
        // Refused only if someone has that name, so go on to the next number.
        if let Ok(trader) = added.await? {
            traders.push(trader);
        }
    }
    Some(())
}

struct Member {
    trader: TraderId,
    /// Orders that may still be waiting, oldest first.
    orders: VecDeque<OrderId>,
    /// Orders on their way to the market.
    placing: usize,
}

impl Member {
    fn new(trader: TraderId) -> Self {
        Self {
            trader,
            orders: VecDeque::new(),
            placing: 0,
        }
    }
}

/// A request on its way.
struct Sent {
    at: Instant,
    /// The member's place in the task's list.
    member: usize,
    answer: Answer,
}

enum Answer {
    Placed(Quantity, oneshot::Receiver<Result<Placed, Refusal>>),
    Cancelled(oneshot::Receiver<Result<Quantity, Refusal>>),
}

/// Acts for a share of the crowd.
struct Task {
    engine: Engine,
    members: Vec<Member>,
    random: Random,
    counts: Counts,
}

impl Task {
    /// Trades until told to stop, then cancels everything that is left. Ends early if the engine stops.
    async fn run(mut self, stopping: watch::Receiver<bool>, total: Arc<Mutex<Counts>>) {
        let _ = self.trade(stopping, total).await;
    }

    async fn trade(
        &mut self,
        stopping: watch::Receiver<bool>,
        total: Arc<Mutex<Counts>>,
    ) -> Option<()> {
        let mut sent = VecDeque::with_capacity(WINDOW);
        let mut prices = Vec::new();
        let mut prices_due = Instant::now();
        while !*stopping.borrow() {
            if Instant::now() >= prices_due {
                prices = current_prices(&self.engine).await?;
                prices_due = Instant::now() + PRICES_EVERY;
                let counts = std::mem::take(&mut self.counts);
                total
                    .lock()
                    .expect("no task panics while counting")
                    .add(&counts);
            }
            while sent.len() < WINDOW {
                // None if everyone it tried is waiting for answers.
                let Some(request) = self.send_next(&prices).await? else {
                    break;
                };
                sent.push_back(request);
            }
            // Half at a time, so that the task is not woken for every answer.
            for _ in 0..sent.len().div_ceil(2) {
                self.hear(sent.pop_front()?).await?;
            }
        }

        while let Some(request) = sent.pop_front() {
            self.hear(request).await?;
        }
        for member in 0..self.members.len() {
            while let Some(order) = self.members[member].orders.pop_front() {
                if sent.len() == WINDOW {
                    self.hear(sent.pop_front()?).await?;
                }
                sent.push_back(self.cancel(member, order).await?);
            }
        }
        while let Some(request) = sent.pop_front() {
            self.hear(request).await?;
        }
        Some(())
    }

    /// Lets someone chosen at random place an order, or cancel their oldest if they have enough. The outer `None` means
    /// that the engine has stopped.
    async fn send_next(&mut self, prices: &[u64]) -> Option<Option<Sent>> {
        let place = self.random.below(self.members.len() as u64) as usize;
        let member = &mut self.members[place];
        if member.orders.len() + member.placing >= ORDERS_KEPT {
            return match member.orders.pop_front() {
                Some(order) => Some(Some(self.cancel(place, order).await?)),
                None => Some(None),
            };
        }

        member.placing += 1;
        let stock = self.random.below(STOCKS.len() as u64) as usize;
        let opening = STOCKS[stock].opening.0;
        let price = (prices[stock] + self.random.below(2 * SPREAD + 1))
            .saturating_sub(SPREAD)
            .clamp(opening / 2, opening * 3 / 2);
        let quantity = Quantity(1 + self.random.below(10) as u32);
        let side = match self.random.below(2) {
            0 => Side::Buy,
            _ => Side::Sell,
        };
        let (reply, answer) = oneshot::channel();
        let request = Request::Place {
            trader: self.members[place].trader,
            stock: StockId(stock),
            side,
            price: Price(price),
            quantity,
            reply,
        };
        let sent = Sent {
            at: Instant::now(),
            member: place,
            answer: Answer::Placed(quantity, answer),
        };
        self.engine.requests.send(request).await.ok()?;
        Some(Some(sent))
    }

    async fn cancel(&mut self, member: usize, order: OrderId) -> Option<Sent> {
        let (reply, answer) = oneshot::channel();
        let request = Request::Cancel {
            trader: self.members[member].trader,
            order,
            reply,
        };
        let sent = Sent {
            at: Instant::now(),
            member,
            answer: Answer::Cancelled(answer),
        };
        self.engine.requests.send(request).await.ok()?;
        Some(sent)
    }

    async fn hear(&mut self, sent: Sent) -> Option<()> {
        match sent.answer {
            Answer::Placed(quantity, answer) => {
                let answer = answer.await.ok()?;
                let member = &mut self.members[sent.member];
                member.placing -= 1;
                // A refusal is an answer too: usually it would have traded with its own order.
                if let Ok(placed) = answer {
                    self.counts.trades += placed.trades.len() as u64;
                    let traded: u32 = placed.trades.iter().map(|trade| trade.quantity.0).sum();
                    if traded < quantity.0 {
                        member.orders.push_back(placed.order);
                    }
                }
            }
            // A refusal means that it traded in the meantime.
            Answer::Cancelled(answer) => {
                let _ = answer.await.ok()?;
            }
        }
        self.counts.waited(sent.at.elapsed());
        Some(())
    }
}

/// Each stock's last price, or its opening price before the first trade. `None` if the engine has stopped.
async fn current_prices(engine: &Engine) -> Option<Vec<u64>> {
    let prices = engine.ask(|reply| Request::Prices { reply }).await?;
    let current = prices.iter().zip(&STOCKS);
    Some(
        current
            .map(|(prices, stock)| prices.last.unwrap_or(stock.opening).0)
            .collect(),
    )
}

/// What happened, with the waits sorted into groups, because keeping every one would take a lot of memory.
struct Counts {
    trades: u64,
    /// Group 0 is under 1 microsecond. Each later one reaches a tenth further than the one before.
    waits: [u64; GROUPS],
}

/// Enough to reach over a minute. Anything longer goes in the last.
const GROUPS: usize = 200;
const STEP: f64 = 1.1;

impl Default for Counts {
    fn default() -> Self {
        Self {
            trades: 0,
            waits: [0; GROUPS],
        }
    }
}

impl Counts {
    fn waited(&mut self, wait: Duration) {
        let microseconds = wait.as_secs_f64() * 1e6;
        // Below 1 this is negative, which becomes 0.
        let group = (microseconds.ln() / STEP.ln()).ceil() as usize;
        self.waits[group.min(GROUPS - 1)] += 1;
    }

    fn add(&mut self, other: &Self) {
        self.trades += other.trades;
        for (own, more) in self.waits.iter_mut().zip(other.waits) {
            *own += more;
        }
    }

    /// The wait that this share of the requests did not go over, in microseconds, to within a tenth.
    fn wait_at(&self, share: f64) -> u64 {
        let wanted = (self.waits.iter().sum::<u64>() as f64 * share).ceil() as u64;
        let mut counted = 0;
        let group = self.waits.iter().position(|waits| {
            counted += waits;
            counted >= wanted
        });
        STEP.powi(group.unwrap_or(0) as i32).round() as u64
    }

    /// Puts this second's figures in the report.
    fn fill(&self, report: &mut Report) {
        report.requests = self.waits.iter().sum();
        report.trades = self.trades;
        report.typical = self.wait_at(0.5);
        report.slow = self.wait_at(0.99);
        if report.line.len() == LINE_SECONDS {
            report.line.remove(0);
        }
        report.line.push(report.requests);
    }
}
