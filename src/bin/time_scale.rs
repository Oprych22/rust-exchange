//! Times the market at one size, to show how it grows: `time_scale market <traders> <stocks> [requests]` or
//! `time_scale prices <prices>`. Without a number of requests, it sends 500,000.
//!
//! One size for each run of the program, so that the memory it prints belongs to that size alone.

use std::collections::VecDeque;
use std::error::Error;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use exchange::book::OrderBook;
use exchange::generator::Random;
use exchange::market::Market;
use exchange::types::{Command, OrderId, Price, Quantity, Side, StockId};

const REQUESTS: usize = 500_000;
const MOVES: usize = 200_000;
/// What one size came to.
struct Timed {
    time: Duration,
    count: usize,
    /// In MB, read while the market or book still exists: once it is dropped, most of its memory has gone back.
    memory: u64,
}

/// How many waiting orders someone keeps before cancelling the oldest.
const ORDERS_KEPT: usize = 5;
/// So much cash and so many shares that nobody runs out.
const PLENTY: u64 = 1_000_000_000_000;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    // One that is not a number leaves the list empty, which shows the usage below.
    let sizes: Result<Vec<usize>, _> = args.iter().skip(1).map(|size| size.parse()).collect();
    let sizes = sizes.unwrap_or_default();
    let timed = match (args.first(), sizes.as_slice()) {
        (Some(&"market"), &[traders, stocks]) if traders > 0 && stocks > 0 => {
            time_market(traders, stocks, REQUESTS)
        }
        (Some(&"market"), &[traders, stocks, requests])
            if traders > 0 && stocks > 0 && requests > 0 =>
        {
            time_market(traders, stocks, requests)
        }
        (Some(&"prices"), &[prices]) if prices > 0 => time_prices(prices),
        _ => {
            eprintln!(
                "usage: time_scale market <traders> <stocks> [requests] | time_scale prices <prices>"
            );
            return ExitCode::FAILURE;
        }
    };
    match timed {
        Ok(Timed {
            time,
            count,
            memory,
        }) => {
            println!(
                "{:.0} ns, {memory} MB",
                time.as_secs_f64() * 1e9 / count as f64
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// Traders take turns at random. Each places small orders near one price, and cancels its oldest once it has enough.
fn time_market(traders: usize, stocks: usize, requests: usize) -> Result<Timed, Box<dyn Error>> {
    let mut market = Market::new(stocks);
    let mut people = Vec::new();
    for number in 0..traders {
        let trader = market
            .add_trader(&format!("trader {number}"), PLENTY, PLENTY)
            .map_err(|refusal| format!("{refusal:?}"))?;
        people.push((trader, VecDeque::with_capacity(ORDERS_KEPT)));
    }
    let mut random = Random::new(1);

    let start = Instant::now();
    for _ in 0..requests {
        let (trader, orders) = &mut people[random.below(traders as u64) as usize];
        if orders.len() == ORDERS_KEPT {
            // It may have traded since, and then this is refused.
            let _ = market.cancel(*trader, orders.pop_front().expect("it has some"));
            continue;
        }
        let side = match random.below(2) {
            0 => Side::Buy,
            _ => Side::Sell,
        };
        let placed = market.place(
            *trader,
            StockId(random.below(stocks as u64) as usize),
            side,
            Price(980 + random.below(41)),
            Quantity(1 + random.below(10) as u32),
        );
        if let Ok(placed) = placed {
            orders.push_back(placed.order);
        }
    }
    let time = start.elapsed();
    let memory = memory()?;
    // Used after the reading, so the compiler cannot drop it before.
    drop(market);
    Ok(Timed {
        time,
        count: requests,
        memory,
    })
}

/// A book with one order at every price on both sides. Orders move to another price on their own side, so none trade.
fn time_prices(prices: usize) -> Result<Timed, Box<dyn Error>> {
    let mut book = OrderBook::new();
    let mut events = Vec::new();
    let mut random = Random::new(1);
    let mut next = 1;
    let mut place = |book: &mut OrderBook, events: &mut Vec<_>, slot: usize, step: u64| {
        // Buys are in the even slots, below every sell.
        let (side, price) = match slot % 2 {
            0 => (Side::Buy, 1 + step),
            _ => (Side::Sell, 1 + prices as u64 + step),
        };
        let id = OrderId(next);
        next += 1;
        let quantity = Quantity(1);
        book.execute(
            Command::Limit {
                id,
                side,
                price: Price(price),
                quantity,
            },
            events,
        );
        id
    };
    let mut orders: Vec<OrderId> = (0..prices * 2)
        .map(|slot| place(&mut book, &mut events, slot, slot as u64 / 2))
        .collect();

    let start = Instant::now();
    for _ in 0..MOVES {
        events.clear();
        let slot = random.below(orders.len() as u64) as usize;
        book.execute(Command::Cancel { id: orders[slot] }, &mut events);
        orders[slot] = place(&mut book, &mut events, slot, random.below(prices as u64));
    }
    let time = start.elapsed();
    let memory = memory()?;
    drop(book);
    Ok(Timed {
        time,
        count: MOVES * 2,
        memory,
    })
}

/// What the whole program holds in memory now, in MB. Linux only.
fn memory() -> Result<u64, Box<dyn Error>> {
    let status = std::fs::read_to_string("/proc/self/status")?;
    let line = status.lines().find(|line| line.starts_with("VmRSS:"));
    let kilobytes = line.and_then(|line| line.split_whitespace().nth(1));
    Ok(kilobytes
        .ok_or("no VmRSS in /proc/self/status")?
        .parse::<u64>()?
        / 1_024)
}
