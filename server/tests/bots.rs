//! Bots, tasks 2 and 3: their turns, the switch and the scores. Run with `cargo test -p market-server --test bots`.

use std::time::Duration;

use exchange::generator::Random;
use exchange::market::{Market, TraderView};
use exchange::types::{Price, Quantity, Refusal, Side, StockId, TraderId};
use market_server::bots::{self, Bot, Player};
use market_server::engine::{Engine, Request, start};
use market_server::habits::{CoinToss, Habit, Plan, Seen};
use market_server::market_maker;
use market_server::stocks::STOCKS;
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// Never trades.
struct Asleep;

impl Habit for Asleep {
    fn name(&self) -> &'static str {
        "Asleep"
    }
    fn decide(&self, _: &Seen, _: &mut Random) -> Option<Plan> {
        None
    }
}

/// A running market with a market maker and bots that take their turns a few milliseconds apart.
struct Trading {
    engine: Engine,
    maker: TraderId,
    bots: Vec<TraderId>,
    on: watch::Sender<bool>,
    drift: watch::Receiver<Vec<i64>>,
    running: JoinHandle<()>,
}

fn play(
    engine: &Engine,
    players: Vec<Player>,
    on: watch::Receiver<bool>,
    drift: watch::Sender<Vec<i64>>,
) -> JoinHandle<()> {
    let engine = engine.clone();
    tokio::spawn(async move { bots::run(engine, &players, on, drift, 1..=3, 1).await })
}

fn trading(add_players: impl FnOnce(&mut Market) -> Vec<Player>) -> Trading {
    let mut market = Market::new(STOCKS.len());
    let maker = market
        .add_trader(market_maker::NAME, market_maker::CASH, market_maker::SHARES)
        .unwrap();
    let players = add_players(&mut market);
    let engine = start(market);
    let (moves, drift) = watch::channel(vec![0; STOCKS.len()]);
    tokio::spawn(market_maker::run(engine.clone(), maker, drift.clone()));
    let (on, switch) = watch::channel(false);
    Trading {
        maker,
        bots: players.iter().map(|player| player.trader).collect(),
        running: play(&engine, players, switch, moves),
        engine,
        on,
        drift,
    }
}

impl Trading {
    async fn trades(&self) -> u64 {
        let history = self
            .engine
            .ask(|reply| Request::History { reply })
            .await
            .unwrap();
        history.recent.last().map_or(0, |timed| timed.trade.number)
    }

    async fn view(&self, trader: TraderId) -> TraderView {
        self.engine
            .ask(|reply| Request::View { trader, reply })
            .await
            .unwrap()
            .unwrap()
    }

    async fn views(&self) -> Vec<TraderView> {
        let mut views = Vec::new();
        for bot in &self.bots {
            views.push(self.view(*bot).await);
        }
        views
    }

    async fn orders(&self) -> usize {
        self.views()
            .await
            .iter()
            .map(|view| view.orders.len())
            .sum()
    }

    async fn trades_reach(&self, number: u64) {
        for _ in 0..1_000 {
            if self.trades().await >= number {
                return;
            }
            pause(10).await;
        }
        panic!("only {} trades in 10 seconds", self.trades().await);
    }

    async fn has_orders(&self, any: bool) {
        for _ in 0..500 {
            if (self.orders().await > 0) == any {
                return;
            }
            pause(2).await;
        }
        panic!("{} orders are waiting", self.orders().await);
    }
}

async fn pause(milliseconds: u64) {
    tokio::time::sleep(Duration::from_millis(milliseconds)).await;
}

#[test]
fn the_bots_join_like_people() {
    let mut market = Market::new(STOCKS.len());
    let players = bots::join(&mut market);

    let names: Vec<_> = players.iter().map(|player| player.bot.name).collect();
    assert_eq!(
        names,
        [
            "Sparrow", "Starling", "Wren", "Robin", "Finch", "Dunnock", "Magpie", "Jackdaw",
            "Rook", "Raven", "Jay", "Crow", "Heron", "Bittern", "Curlew", "Egret", "Avocet",
            "Snipe"
        ]
    );
    let ann = market.join("Ann").unwrap();
    for player in &players {
        assert_eq!(
            market.view(player.trader).unwrap().account,
            market.view(ann).unwrap().account
        );
    }
    assert_eq!(market.join("heron"), Err(Refusal::NameTaken));
}

#[test]
fn there_are_six_bots_of_each_habit() {
    let bots = bots::all();
    for habit in ["Random", "Trend", "Dips"] {
        let same = bots.iter().filter(|bot| bot.habit.name() == habit);
        assert_eq!(same.count(), 6, "{habit}");
    }
    let names: std::collections::HashSet<_> = bots.iter().map(|bot| bot.name).collect();
    assert_eq!(names.len(), 18);
}

#[tokio::test]
async fn nothing_happens_until_switched_on() {
    let market = trading(bots::join);
    pause(50).await;
    assert_eq!(market.trades().await, 0);
    assert_eq!(*market.drift.borrow(), [0; STOCKS.len()]);

    market.on.send_replace(true);
    market.trades_reach(100).await;
    assert_ne!(*market.drift.borrow(), [0; STOCKS.len()]);
}

#[tokio::test]
async fn off_leaves_no_orders() {
    let market = trading(bots::join);
    market.on.send_replace(true);
    market.has_orders(true).await;

    // Too quick for the bots to notice, and then slow enough that they do.
    for gap in [0, 1, 5, 20] {
        for on in [false, true, false] {
            market.on.send_replace(on);
            pause(gap).await;
        }
        market.has_orders(false).await;
        pause(20).await;
        assert_eq!(market.orders().await, 0, "with {gap} ms between");
        market.on.send_replace(true);
        market.has_orders(true).await;
    }
    market.on.send_replace(false);
    pause(50).await;
    assert_eq!(market.orders().await, 0);
    let (trades, before) = (market.trades().await, market.views().await);
    let drift = market.drift.borrow().clone();
    pause(50).await;
    assert_eq!(*market.drift.borrow(), drift, "prices stand still again");
    assert_eq!(market.trades().await, trades, "they have stopped");
    assert_eq!(market.views().await, before);

    // On again carries on with what they had. Bots that do nothing show that nothing was reset.
    market.running.abort();
    let asleep = market.bots.iter().map(|trader| Player {
        trader: *trader,
        bot: Bot {
            name: "Asleep",
            habit: Box::new(Asleep),
        },
    });
    let (moves, _) = watch::channel(vec![0; STOCKS.len()]);
    let _running = play(
        &market.engine,
        asleep.collect(),
        market.on.subscribe(),
        moves,
    );
    market.on.send_replace(true);
    pause(50).await;
    assert_eq!(market.views().await, before);
}

#[tokio::test]
async fn nothing_appears_or_disappears() {
    let market = trading(bots::join);
    market.on.send_replace(true);
    market.trades_reach(500).await;
    market.on.send_replace(false);
    market.has_orders(false).await;
    pause(50).await;

    let mut everyone = market.views().await;
    everyone.push(market.view(market.maker).await);
    let accounts = || everyone.iter().map(|view| &view.account);
    let cash: u64 = accounts().map(|own| own.free_cash + own.held_cash).sum();
    assert_eq!(cash, market_maker::CASH + 18 * 1_000_000);
    for stock in 0..STOCKS.len() {
        let shares = accounts().map(|own| own.shares[stock].free + own.shares[stock].held);
        assert_eq!(shares.sum::<u64>(), market_maker::SHARES + 18 * 20);
    }
}

#[tokio::test]
async fn a_bot_with_nothing_does_not_stop_the_rest() {
    let market = trading(|market| {
        [("Poor", 0, 0), ("Rich", 1_000_000, 20)]
            .map(|(name, cash, shares)| Player {
                trader: market.add_trader(name, cash, shares).unwrap(),
                bot: Bot {
                    name,
                    habit: Box::new(CoinToss),
                },
            })
            .into()
    });
    market.on.send_replace(true);
    market.trades_reach(20).await;
}

/// Every stock's opening price, plus this much.
fn prices(above: u64) -> Vec<Price> {
    let price = |stock: &market_server::stocks::Stock| Price(stock.opening.0 + above);
    STOCKS.iter().map(price).collect()
}

/// A market in which only the first bot does anything, and what it is worth at these prices.
fn worth(prices: &[Price], act: impl FnOnce(&mut Market, TraderId)) -> (u64, i64) {
    let mut market = Market::new(STOCKS.len());
    let players = bots::join(&mut market);
    act(&mut market, players[0].trader);
    let account = market.view(players[0].trader).unwrap().account;
    let score = bots::score(&players[0], &account, prices);
    assert_eq!((score.name, score.habit), ("Sparrow", "Random"));
    (score.worth, score.ahead)
}

#[test]
fn everyone_starts_level() {
    assert_eq!(worth(&prices(0), |_, _| {}), (2_397_600, 0));
}

#[test]
fn a_rising_market_is_not_skill() {
    assert_eq!(worth(&prices(100), |_, _| {}), (2_413_600, 0));
}

#[test]
fn what_is_set_aside_still_counts() {
    let with_orders = worth(&prices(0), |market, bot| {
        for (side, price) in [(Side::Buy, 9_000), (Side::Sell, 11_000)] {
            market
                .place(bot, StockId(0), side, Price(price), Quantity(5))
                .unwrap();
        }
    });
    assert_eq!(with_orders, (2_397_600, 0));
}

#[test]
fn buying_before_a_rise_is_skill() {
    let mut now = prices(0);
    now[0] = Price(10_100);
    let bought = worth(&now, |market, bot| {
        let ann = market.join("Ann").unwrap();
        for (trader, side) in [(ann, Side::Sell), (bot, Side::Buy)] {
            market
                .place(trader, StockId(0), side, Price(10_000), Quantity(5))
                .unwrap();
        }
    });
    // Twenty shares gained 100p each, which is not skill, and five more did, which is.
    assert_eq!(bought, (2_397_600 + 2_500, 500));
}

#[tokio::test]
async fn the_best_comes_first() {
    let mut market = Market::new(STOCKS.len());
    let players = bots::join(&mut market);
    // The third bot sells above the opening price, so it is ahead and the fourth, who paid, is behind.
    for (player, side) in [(6, Side::Sell), (7, Side::Buy)] {
        market
            .place(
                players[player].trader,
                StockId(0),
                side,
                Price(10_100),
                Quantity(5),
            )
            .unwrap();
    }
    // Someone else then trades at the opening price.
    let ann = market.join("Ann").unwrap();
    let ben = market.join("Ben").unwrap();
    for (trader, side) in [(ann, Side::Sell), (ben, Side::Buy)] {
        market
            .place(trader, StockId(0), side, Price(10_000), Quantity(1))
            .unwrap();
    }

    let (sender, mut scores) = watch::channel(Vec::new());
    let engine = start(market);
    tokio::spawn(async move { bots::keep_score(engine, &players, sender).await });
    scores.changed().await.unwrap();
    let table: Vec<_> = scores
        .borrow()
        .iter()
        .map(|score| (score.name, score.ahead))
        .collect();
    assert_eq!(
        table,
        [
            ("Magpie", 500),
            ("Sparrow", 0),
            ("Starling", 0),
            ("Wren", 0),
            ("Robin", 0),
            ("Finch", 0),
            ("Dunnock", 0),
            ("Rook", 0),
            ("Raven", 0),
            ("Jay", 0),
            ("Crow", 0),
            ("Heron", 0),
            ("Bittern", 0),
            ("Curlew", 0),
            ("Egret", 0),
            ("Avocet", 0),
            ("Snipe", 0),
            ("Jackdaw", -500)
        ]
    );
}
