//! How often a stock has nobody to buy from or sell to while the bots trade at their real pace: `time_gaps [seconds]`.
//!
//! The market maker replaces its offers whenever a price moves, and a stock can be bare in between.

use std::time::Duration;

use exchange::market::Market;
use market_server::bots::{self, PACE};
use market_server::engine::{self, Request};
use market_server::market_maker;
use market_server::stocks::STOCKS;
use tokio::sync::watch;
use tokio::time::{Instant, MissedTickBehavior};

const LOOK_EVERY: Duration = Duration::from_millis(5);

#[tokio::main]
async fn main() {
    let seconds = match std::env::args().nth(1).map(|text| text.parse::<u64>()) {
        None => 50,
        Some(Ok(seconds)) if seconds > 0 => seconds,
        Some(_) => {
            eprintln!("usage: time_gaps [seconds]");
            std::process::exit(1);
        }
    };

    let mut market = Market::new(STOCKS.len());
    let maker = market
        .add_trader(market_maker::NAME, market_maker::CASH, market_maker::SHARES)
        .expect("the first name is free");
    let players = bots::join(&mut market);
    let engine = engine::start(market);
    let (moves, drift) = watch::channel(vec![0; STOCKS.len()]);
    // Kept, because the bots stop when it goes.
    let (_on, switch) = watch::channel(true);
    tokio::spawn(market_maker::run(engine.clone(), maker, drift));
    let trading = engine.clone();
    tokio::spawn(async move { bots::run(trading, &players, switch, moves, PACE, 1).await });
    // Time to put out the first offers.
    tokio::time::sleep(Duration::from_secs(1)).await;

    let mut ticks = tokio::time::interval(LOOK_EVERY);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let end = Instant::now() + Duration::from_secs(seconds);
    let (mut looks, mut bare) = (0_u64, 0_u64);
    while Instant::now() < end {
        ticks.tick().await;
        let prices = engine.ask(|reply| Request::Prices { reply }).await;
        let prices = prices.expect("the engine is running");
        looks += prices.len() as u64;
        let empty = |stock: &&engine::Prices| stock.buys.is_empty() || stock.sells.is_empty();
        bare += prices.iter().filter(empty).count() as u64;
    }
    let history = engine.ask(|reply| Request::History { reply }).await;
    let history = history.expect("the engine is running");
    let trades = history.recent.last().map_or(0, |timed| timed.trade.number);
    println!(
        "{bare} of {looks} looks at a stock found no bid or no offer ({:.4}%). {:.2} trades a second.",
        bare as f64 * 100.0 / looks as f64,
        trades as f64 / (seconds + 1) as f64
    );
}
