//! Plays the bots against each other as fast as it can, to see whether the contest is fair:
//! `bot_trial [seeds] [turns]`.
//!
//! It drives the market directly, with no threads inside a game and no waiting, so a seed always gives the same result.
//! 40,000 turns are about an hour of real play: 18 bots taking a turn every 1.6 seconds on average.

use std::process::ExitCode;

use exchange::generator::Random;
use exchange::market::{Market, Trade};
use exchange::types::{Price, StockId, TraderId};
use market_server::bots::{self, Player, Score};
use market_server::drift::Drift;
use market_server::habits::Seen;
use market_server::market_maker;
use market_server::stocks::STOCKS;

const HABITS: [&str; 3] = ["Random", "Trend", "Dips"];

/// What came of one seed.
struct Game {
    /// In the order of `bots::all()`.
    scores: Vec<Score>,
    /// Trades each bot was in during the last tenth of the turns.
    late_trades: Vec<usize>,
}

fn main() -> ExitCode {
    let mut arguments = std::env::args().skip(1).map(|text| text.parse::<u64>());
    let (Ok(seeds), Ok(turns)) = (
        arguments.next().unwrap_or(Ok(200)),
        arguments.next().unwrap_or(Ok(40_000)),
    ) else {
        eprintln!("usage: bot_trial [seeds] [turns]");
        return ExitCode::FAILURE;
    };

    let games = play_all(seeds, turns);
    report(&games);
    ExitCode::SUCCESS
}

/// Shares the seeds out among the processors. Each game is on its own, so this does not change any result.
fn play_all(seeds: u64, turns: u64) -> Vec<Game> {
    // Half of them, to leave room for everything else on the machine.
    let threads = std::thread::available_parallelism().map_or(1, |count| count.get().div_ceil(2));
    let mut games: Vec<(u64, Game)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads as u64)
            .map(|first| {
                scope.spawn(move || {
                    (first + 1..=seeds)
                        .step_by(threads)
                        .map(|seed| (seed, play(seed, turns)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("a game does not panic"))
            .collect()
    });
    games.sort_by_key(|(seed, _)| *seed);
    games.into_iter().map(|(_, game)| game).collect()
}

fn play(seed: u64, turns: u64) -> Game {
    let mut random = Random::new(seed);
    let mut market = Market::new(STOCKS.len());
    let maker = market
        .add_trader(market_maker::NAME, market_maker::CASH, market_maker::SHARES)
        .expect("the first name is free");
    let players = bots::join(&mut market);
    let mut trades: Vec<Vec<Price>> = vec![Vec::new(); STOCKS.len()];
    let mut late_trades = vec![0; players.len()];
    let mut drift = Drift::new();
    for stock in 0..STOCKS.len() {
        replace_offers(&mut market, maker, StockId(stock), 0);
    }

    for turn in 0..turns {
        let player = &players[random.below(players.len() as u64) as usize];
        let stock = StockId(random.below(STOCKS.len() as u64) as usize);
        let mut new = take_turn(&mut market, player, stock, &trades[stock.0], &mut random);

        // The market maker follows its own trades and the drift. Its new offers can trade with a bot's waiting order,
        // and then it needs newer ones.
        let before = drift.moved()[stock.0];
        drift.turn(stock, &mut random);
        let moved = drift.moved()[stock.0];
        let mut stale = moved != before || new.iter().any(|trade| is_in(trade, maker));
        while stale {
            let more = replace_offers(&mut market, maker, stock, moved);
            stale = !more.is_empty();
            new.extend(more);
        }

        trades[stock.0].extend(new.iter().map(|trade| trade.price));
        if turn >= turns - turns / 10 {
            for (count, player) in late_trades.iter_mut().zip(&players) {
                *count += new
                    .iter()
                    .filter(|trade| is_in(trade, player.trader))
                    .count();
            }
        }
    }

    let prices: Vec<Price> = STOCKS
        .iter()
        .enumerate()
        .map(|(number, stock)| market.last_price(StockId(number)).unwrap_or(stock.opening))
        .collect();
    let scores = players
        .iter()
        .map(|player| {
            let view = market
                .view(player.trader)
                .expect("every bot has an account");
            bots::score(player, &view.account, &prices)
        })
        .collect();
    Game {
        scores,
        late_trades,
    }
}

fn is_in(trade: &Trade, trader: TraderId) -> bool {
    [trade.buyer, trade.seller].contains(&trader)
}

/// The same steps as a turn in `bots`, without the engine thread.
fn take_turn(
    market: &mut Market,
    player: &Player,
    stock: StockId,
    trades: &[Price],
    random: &mut Random,
) -> Vec<Trade> {
    use exchange::types::Side::{Buy, Sell};

    cancel_orders(market, player.trader, stock);
    let best = |side| {
        market
            .best_prices(stock, side, 1)
            .first()
            .map(|level| level.0)
    };
    let seen = Seen {
        bid: best(Buy),
        offer: best(Sell),
        trades,
    };
    let Some(plan) = player.bot.habit.decide(&seen, random) else {
        return Vec::new();
    };
    market
        .place(player.trader, stock, plan.side, plan.price, plan.quantity)
        .map_or(Vec::new(), |placed| placed.trades)
}

/// Ends with the same offers as the market maker's, without the engine thread.
fn replace_offers(market: &mut Market, maker: TraderId, stock: StockId, moved: i64) -> Vec<Trade> {
    cancel_orders(market, maker, stock);
    let account = market.view(maker).expect("it has an account").account;
    let own = account.shares[stock.0];
    let start = STOCKS[stock.0].opening.0.saturating_add_signed(moved);
    market_maker::offers(Price(start), own.free + own.held)
        .into_iter()
        // A refusal means that it cannot afford this one.
        .filter_map(|(side, price, quantity)| {
            market.place(maker, stock, side, price, quantity).ok()
        })
        .flat_map(|placed| placed.trades)
        .collect()
}

fn cancel_orders(market: &mut Market, trader: TraderId, stock: StockId) {
    let orders = market.view(trader).expect("it has an account").orders;
    for order in orders.iter().filter(|order| order.stock == stock) {
        market
            .cancel(trader, order.id)
            .expect("it is still waiting");
    }
}

fn report(games: &[Game]) {
    let Some(first) = games.first() else { return };
    print!("Pounds ahead of doing nothing, and trades in the last tenth\n\nseed");
    for score in &first.scores {
        print!("{:>17}", score.name);
    }
    println!();
    for (number, game) in games.iter().enumerate() {
        print!("{:>4}", number + 1);
        for (score, trades) in game.scores.iter().zip(&game.late_trades) {
            print!("{:>10.2} ({trades:>4})", score.ahead as f64 / 100.0);
        }
        println!();
    }

    let mut firsts = [0; HABITS.len()];
    let mut lasts = [0; HABITS.len()];
    let mut totals = [0; HABITS.len()];
    let mut quiet = 0;
    for game in games {
        // What the bots with a habit made together.
        let ahead = HABITS.map(|habit| {
            let same = game.scores.iter().filter(|score| score.habit == habit);
            same.map(|score| score.ahead).sum::<i64>()
        });
        for place in 0..HABITS.len() {
            totals[place] += ahead[place];
            firsts[place] += usize::from(ahead.iter().all(|other| *other <= ahead[place]));
            lasts[place] += usize::from(ahead.iter().all(|other| *other >= ahead[place]));
        }
        let trading = HABITS.iter().filter(|habit| {
            let mut bots = game.scores.iter().zip(&game.late_trades);
            bots.any(|(score, trades)| score.habit == **habit && *trades > 0)
        });
        quiet += usize::from(trading.count() < HABITS.len());
    }

    println!("\nhabit    average   first    last");
    for (place, habit) in HABITS.iter().enumerate() {
        println!(
            "{habit:<7}{:>9.2}{:>8}{:>8}",
            totals[place] as f64 / 100.0 / games.len() as f64,
            firsts[place],
            lasts[place]
        );
    }
    let all = games.len();
    // Random is there for the others to beat, so it may always be last.
    let fair = quiet == 0 && firsts.iter().all(|count| *count < all);
    println!(
        "\nA habit had stopped trading in {quiet} of {all}. {}",
        if fair { "Fair." } else { "Not fair." }
    );
}
