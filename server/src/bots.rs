//! The bots: who they are, when they take their turns, the switch that starts and stops them, and who is winning.
//!
//! They follow the same rules as people and use the same channel. `habits` decides what each of them does.

use std::ops::RangeInclusive;
use std::time::Duration;

use exchange::accounts::Account;
use exchange::generator::Random;
use exchange::market::{Market, STARTING_CASH, STARTING_SHARES};
use exchange::types::{Price, StockId, TraderId};
use tokio::sync::watch;
use tokio::time::{Instant, MissedTickBehavior};

use crate::drift::Drift;
use crate::engine::{Engine, Request};
use crate::habits::{CoinToss, Dips, Habit, Seen, Trend};
use crate::stocks::STOCKS;

/// Milliseconds between one bot's turns.
pub const PACE: RangeInclusive<u64> = 800..=2_400;

/// How often the scores are worked out. Every page is sent the whole table, and scores change slowly.
const SCORE_INTERVAL: Duration = Duration::from_secs(5);

pub struct Bot {
    pub name: &'static str,
    /// `Box<dyn Habit>` holds any type that is a `Habit`. C#: a field of an interface type.
    pub habit: Box<dyn Habit>,
}

/// A bot and its account.
pub struct Player {
    pub trader: TraderId,
    pub bot: Bot,
}

/// The bots that follow prices differ in how big a move they wait for. Check any change with `bot_trial`.
pub fn all() -> Vec<Bot> {
    vec![
        bot("Sparrow", CoinToss),
        bot("Starling", CoinToss),
        bot("Wren", CoinToss),
        bot("Robin", CoinToss),
        bot("Finch", CoinToss),
        bot("Dunnock", CoinToss),
        bot("Magpie", Trend { smallest_move: 5 }),
        bot("Jackdaw", Trend { smallest_move: 10 }),
        bot("Rook", Trend { smallest_move: 3 }),
        bot("Raven", Trend { smallest_move: 4 }),
        bot("Jay", Trend { smallest_move: 6 }),
        bot("Crow", Trend { smallest_move: 8 }),
        bot("Heron", Dips { smallest_move: 7 }),
        bot("Bittern", Dips { smallest_move: 11 }),
        bot("Curlew", Dips { smallest_move: 6 }),
        bot("Egret", Dips { smallest_move: 8 }),
        bot("Avocet", Dips { smallest_move: 9 }),
        bot("Snipe", Dips { smallest_move: 10 }),
    ]
}

fn bot(name: &'static str, habit: impl Habit + 'static) -> Bot {
    Bot {
        name,
        habit: Box::new(habit),
    }
}

/// Gives every bot the same start as a person. They do not use up places meant for people.
pub fn join(market: &mut Market) -> Vec<Player> {
    all()
        .into_iter()
        .map(|bot| Player {
            trader: market
                .add_trader(bot.name, STARTING_CASH, STARTING_SHARES)
                .expect("the bots join before anyone can take their names"),
            bot,
        })
        .collect()
}

/// Gives the bots their turns while the switch is on. When it goes off they cancel their orders and wait. Runs until
/// the engine stops. The same `seed` makes the same random choices.
///
/// Prices drift with their turns, so they stand still while the bots are off.
pub async fn run(
    engine: Engine,
    players: &[Player],
    mut on: watch::Receiver<bool>,
    moves: watch::Sender<Vec<i64>>,
    pace: RangeInclusive<u64>,
    seed: u64,
) {
    let mut random = Random::new(seed);
    let mut drift = Drift::new();
    loop {
        for player in players {
            if cancel_orders(&engine, player.trader, None).await.is_none() {
                return;
            }
        }
        if on.wait_for(|on| *on).await.is_err() {
            return;
        }

        // The first turns are spread out, so that the bots do not all move together.
        let mut turns: Vec<Instant> = players
            .iter()
            .map(|_| after(random.below(pace.end() + 1)))
            .collect();
        while *on.borrow_and_update() {
            let Some((next, &due)) = turns.iter().enumerate().min_by_key(|(_, due)| **due) else {
                return;
            };
            // The switch is only looked at between turns, so a turn is never left half done.
            tokio::select! {
                changed = on.changed() => if changed.is_err() { return },
                () = tokio::time::sleep_until(due) => {
                    let stock = StockId(random.below(STOCKS.len() as u64) as usize);
                    if take_turn(&engine, &players[next], stock, &mut random).await.is_none() {
                        return;
                    }
                    // After the turn, so that the market maker has time to follow before the next one.
                    drift.turn(stock, &mut random);
                    moves.send_replace(drift.moved().to_vec());
                    let wait = pace.start() + random.below(pace.end() - pace.start() + 1);
                    turns[next] = after(wait);
                }
            }
        }
    }
}

fn after(milliseconds: u64) -> Instant {
    Instant::now() + Duration::from_millis(milliseconds)
}

/// Looks at one stock and places at most one order in it. `None` if the engine has stopped.
async fn take_turn(
    engine: &Engine,
    player: &Player,
    stock: StockId,
    random: &mut Random,
) -> Option<()> {
    let trader = player.trader;
    // First, so that it neither counts its own order as someone else's nor trades with itself.
    cancel_orders(engine, trader, Some(stock)).await?;

    let prices = engine.ask(|reply| Request::Prices { reply }).await?;
    let trades: Vec<Price> = engine
        .ask(|reply| Request::StockTrades { stock, reply })
        .await?
        .expect("the stock is in the list")
        .iter()
        .map(|timed| timed.trade.price)
        .collect();
    let seen = Seen {
        bid: prices[stock.0].buys.first().map(|level| level.0),
        offer: prices[stock.0].sells.first().map(|level| level.0),
        trades: &trades,
    };

    if let Some(plan) = player.bot.habit.decide(&seen, random) {
        // A refusal means that it cannot afford this. It may do better next time.
        let _ = engine
            .ask(|reply| Request::Place {
                trader,
                stock,
                side: plan.side,
                price: plan.price,
                quantity: plan.quantity,
                reply,
            })
            .await?;
    }
    Some(())
}

/// In one stock, or in all of them. `None` if the engine has stopped.
async fn cancel_orders(engine: &Engine, trader: TraderId, stock: Option<StockId>) -> Option<()> {
    let view = engine
        .ask(|reply| Request::View { trader, reply })
        .await?
        .expect("every bot has an account");
    for order in view.orders {
        if stock.is_none_or(|stock| stock == order.stock) {
            // A refusal means that it traded in the meantime.
            let _ = engine
                .ask(|reply| Request::Cancel {
                    trader,
                    order: order.id,
                    reply,
                })
                .await?;
        }
    }
    Some(())
}

/// The web server's ends of the two channels: it moves the switch and reads the scores.
#[derive(Clone)]
pub struct Controls {
    pub on: watch::Sender<bool>,
    pub scores: watch::Receiver<Vec<Score>>,
}

/// How one bot is doing, in pence.
#[derive(Debug, Clone, PartialEq)]
pub struct Score {
    pub name: &'static str,
    pub habit: &'static str,
    pub worth: u64,
    /// How much better off it is than if it had never traded. A price that rises for everyone does not change this.
    pub ahead: i64,
}

/// `prices` has each stock's last price, or its opening price before the first trade.
pub fn score(player: &Player, account: &Account, prices: &[Price]) -> Score {
    let mut worth = account.free_cash + account.held_cash;
    let mut untouched = STARTING_CASH;
    for (own, price) in account.shares.iter().zip(prices) {
        worth += (own.free + own.held) * price.0;
        untouched += STARTING_SHARES * price.0;
    }
    Score {
        name: player.bot.name,
        habit: player.bot.habit.name(),
        worth,
        ahead: worth as i64 - untouched as i64,
    }
}

/// Works out the scores every few seconds, on or off, because people move the prices too. The best comes first. Runs until
/// the engine stops.
pub async fn keep_score(engine: Engine, players: &[Player], scores: watch::Sender<Vec<Score>>) {
    let mut ticks = tokio::time::interval(SCORE_INTERVAL);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        let Some(table) = table(&engine, players).await else {
            return;
        };
        scores.send_if_modified(|current| {
            let changed = *current != table;
            *current = table;
            changed
        });
    }
}

/// `None` if the engine has stopped.
async fn table(engine: &Engine, players: &[Player]) -> Option<Vec<Score>> {
    let prices: Vec<Price> = engine
        .ask(|reply| Request::Prices { reply })
        .await?
        .iter()
        .zip(&STOCKS)
        .map(|(prices, stock)| prices.last.unwrap_or(stock.opening))
        .collect();
    let mut table = Vec::new();
    for player in players {
        let trader = player.trader;
        let view = engine
            .ask(|reply| Request::View { trader, reply })
            .await?
            .expect("every bot has an account");
        table.push(score(player, &view.account, &prices));
    }
    // This sort keeps equal ones in the order they were in.
    table.sort_by_key(|score| std::cmp::Reverse(score.ahead));
    Some(table)
}
