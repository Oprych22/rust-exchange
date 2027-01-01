//! Times the market without the web on a file of orders: `time_market <file> [runs]`, 10 runs if not given.
//!
//! This is the engine plus everything `Market` adds: who owns what, setting cash and shares aside, and settling trades.
//! The orders are shared among 1,000 traders and 8 stocks. Looking up each order's market id is included in the time.

use std::error::Error;
use std::hint::black_box;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use exchange::market::Market;
use exchange::reader::read_commands;
use exchange::types::{Command, OrderId, StockId, TraderId};

/// Enough that few reach the limit of 50 waiting orders, or this would mostly time refusals.
const TRADERS: u64 = 1_000;
const STOCKS: u64 = 8;
/// So much cash and so many shares that nobody runs out.
const PLENTY: u64 = 1_000_000_000_000;

/// What became of the requests in one run.
#[derive(Default)]
struct Counts {
    traded: usize,
    waiting: usize,
    cancelled: usize,
    refused: usize,
}

fn main() -> ExitCode {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: time_market <file>");
        return ExitCode::FAILURE;
    };
    let runs = match std::env::args().nth(2).map(|runs| runs.parse()) {
        None => 10,
        Some(Ok(runs)) if runs > 0 => runs,
        Some(_) => {
            eprintln!("runs must be a number above 0");
            return ExitCode::FAILURE;
        }
    };
    match time_file(&path, runs) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{path}: {error}");
            ExitCode::FAILURE
        }
    }
}

fn time_file(path: &str, runs: usize) -> Result<(), Box<dyn Error>> {
    let commands = read_commands(&std::fs::read_to_string(path)?)?;
    if commands.is_empty() {
        return Err("no commands to time".into());
    }

    let mut speeds: Vec<f64> = Vec::with_capacity(runs);
    for run in 1..=runs {
        let (elapsed, counts) = time_once(&commands)?;
        let speed = commands.len() as f64 / elapsed.as_secs_f64();
        if run == 1 {
            println!(
                "requests: {} traded at once, {} waited, {} cancelled, {} refused",
                counts.traded, counts.waiting, counts.cancelled, counts.refused
            );
        }
        println!("run {run:2}: {speed:>12.0} requests per second");
        speeds.push(speed);
    }

    speeds.sort_by(f64::total_cmp);
    let median = (speeds[(runs - 1) / 2] + speeds[runs / 2]) / 2.0;
    println!(
        "median: {median:>12.0} requests per second, {:.1} ns per request ({} requests)",
        1e9 / median,
        commands.len()
    );
    Ok(())
}

/// Sends every command to a new market.
fn time_once(commands: &[Command]) -> Result<(Duration, Counts), Box<dyn Error>> {
    let mut market = Market::new(STOCKS as usize);
    let mut traders: Vec<TraderId> = Vec::new();
    for number in 0..TRADERS {
        let added = market.add_trader(&format!("trader {number}"), PLENTY, PLENTY);
        traders.push(added.map_err(|refusal| format!("{refusal:?}"))?);
    }
    // The market gives out its own ids. The file's ids count up from 1, so its id is the place in this list.
    let mut market_ids = vec![OrderId(u64::MAX); commands.len() + 1];
    let mut counts = Counts::default();

    let start = Instant::now();
    for command in commands {
        match *command {
            Command::Limit {
                id,
                side,
                price,
                quantity,
            } => {
                let trader = traders[(id.0 % TRADERS) as usize];
                let stock = StockId((id.0 / TRADERS % STOCKS) as usize);
                match black_box(market.place(trader, stock, side, price, quantity)) {
                    Ok(placed) => {
                        market_ids[id.0 as usize] = placed.order;
                        if placed.trades.is_empty() {
                            counts.waiting += 1;
                        } else {
                            counts.traded += 1;
                        }
                    }
                    Err(_) => counts.refused += 1,
                }
            }
            Command::Cancel { id } => {
                let trader = traders[(id.0 % TRADERS) as usize];
                // Some cancels in the file are for an id that was never used.
                let order = market_ids
                    .get(id.0 as usize)
                    .copied()
                    .unwrap_or(OrderId(u64::MAX));
                match black_box(market.cancel(trader, order)) {
                    Ok(_) => counts.cancelled += 1,
                    Err(_) => counts.refused += 1,
                }
            }
        }
    }
    Ok((start.elapsed(), counts))
}
