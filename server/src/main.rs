//! Runs the market. `MARKET_ADDR` sets the address; the default can only be reached from this machine.
//! `MARKET_PUBLIC=1` makes it the copy that strangers use, which only a tunnel on this machine may reach.

use std::error::Error;
use std::time::{SystemTime, UNIX_EPOCH};

use exchange::market::Market;
use market_server::bots::{self, PACE};
use market_server::crowd::{self, Report};
use market_server::stocks::STOCKS;
use market_server::web::{self, Mode};
use market_server::{engine, market_maker};
use tokio::net::TcpListener;
use tokio::sync::watch;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let address = std::env::var("MARKET_ADDR").unwrap_or_else(|_| "127.0.0.1:8132".to_string());
    let mode = match std::env::var("MARKET_PUBLIC").as_deref() {
        Ok("1") => Mode::Public,
        Ok(other) => return Err(format!("MARKET_PUBLIC is 1 or not given, not {other:?}").into()),
        Err(_) => Mode::Home,
    };

    // First, so that a wrong address ends it before anything has started.
    let listener = TcpListener::bind(&address).await?;
    let address = listener.local_addr()?;
    // The tunnel says who each visitor is. Anyone who could reach this directly could say they are someone else.
    if mode == Mode::Public && !address.ip().is_loopback() {
        return Err(format!("the public market must listen on 127.0.0.1, not {address}").into());
    }

    let mut market = Market::new(STOCKS.len());
    let maker = market
        .add_trader(market_maker::NAME, market_maker::CASH, market_maker::SHARES)
        .expect("the first name in a new market is free");
    let players = bots::join(&mut market);
    let engine = engine::start(market);

    let (moves, drift) = watch::channel(vec![0; STOCKS.len()]);
    let (on, switch) = watch::channel(mode == Mode::Public);
    let (send_scores, scores) = watch::channel(Vec::new());
    let bot_controls = bots::Controls { on, scores };
    let (size, _) = watch::channel(0);
    let (send_report, report) = watch::channel(Report::default());
    let crowd_controls = crowd::Controls {
        size: size.clone(),
        report,
    };
    // A different game each time.
    let seed = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;

    println!("Market open on http://{address}");

    // A page that cannot trade is worse than no page, so the program ends with its engine and gets restarted.
    tokio::select! {
        ended = web::serve(listener, engine.clone(), bot_controls, crowd_controls, mode) => Ok(ended?),
        // Only ends if the engine does. It runs here, not as its own task, so that a panic in it ends the program too.
        () = market_maker::run(engine.clone(), maker, drift) => Err("the market maker stopped".into()),
        () = bots::run(engine.clone(), &players, switch, moves, PACE, seed) => Err("the bots stopped".into()),
        () = bots::keep_score(engine.clone(), &players, send_scores) => Err("the scores stopped".into()),
        () = crowd::run(engine.clone(), size, send_report, crowd::LONGEST) => Err("the stress test stopped".into()),
        () = engine.requests.closed() => Err("the engine thread stopped".into()),
    }
}
