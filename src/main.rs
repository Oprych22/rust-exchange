//! Replays a file of orders: `rust-exchange <file> [--events]`.

use std::error::Error;
use std::io::{self, BufWriter, Write};
use std::process::ExitCode;

use exchange::book::OrderBook;
use exchange::reader::read_commands;
use exchange::types::Event;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (path, show_events) = match args.as_slice() {
        [path] if !path.starts_with("--") => (path, false),
        [path, flag] if flag == "--events" => (path, true),
        _ => {
            eprintln!("usage: rust-exchange <file> [--events]");
            return ExitCode::FAILURE;
        }
    };

    match replay(path, show_events) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{path}: {error}");
            ExitCode::FAILURE
        }
    }
}

/// `Box<dyn Error>` means any kind of error, so `?` works for file and reader errors alike.
fn replay(path: &str, show_events: bool) -> Result<(), Box<dyn Error>> {
    let commands = read_commands(&std::fs::read_to_string(path)?)?;
    let mut out = BufWriter::new(io::stdout().lock());

    let mut book = OrderBook::new();
    let mut events = Vec::new();
    let (mut accepted, mut trades, mut traded_quantity) = (0u64, 0u64, 0u64);
    let (mut cancelled, mut rejected) = (0u64, 0u64);

    for command in &commands {
        events.clear();
        book.execute(*command, &mut events);

        for event in &events {
            if show_events {
                writeln!(out, "{event:?}")?;
            }
            match event {
                Event::Accepted { .. } => accepted += 1,
                Event::Traded { quantity, .. } => {
                    trades += 1;
                    traded_quantity += u64::from(quantity.0);
                }
                Event::Cancelled { .. } => cancelled += 1,
                Event::Rejected { .. } => rejected += 1,
            }
        }
    }

    writeln!(
        out,
        "commands {}, accepted {accepted}, trades {trades}, traded quantity {traded_quantity}, \
         cancelled {cancelled}, rejected {rejected}",
        commands.len()
    )?;
    out.flush()?;
    Ok(())
}
