//! Times the engine alone on a file of orders: `time_engine <file>`.
//!
//! The file is read into memory first, so reading and parsing are not timed.

use std::error::Error;
use std::hint::black_box;
use std::process::ExitCode;
use std::time::Instant;

use exchange::book::OrderBook;
use exchange::reader::read_commands;
use exchange::types::Command;

const RUNS: usize = 10;

fn main() -> ExitCode {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: time_engine <file>");
        return ExitCode::FAILURE;
    };
    match time_file(&path) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{path}: {error}");
            ExitCode::FAILURE
        }
    }
}

fn time_file(path: &str) -> Result<(), Box<dyn Error>> {
    let commands = read_commands(&std::fs::read_to_string(path)?)?;
    if commands.is_empty() {
        return Err("no commands to time".into());
    }

    let mut speeds: Vec<f64> = Vec::with_capacity(RUNS);
    for run in 1..=RUNS {
        let speed = time_once(&commands);
        println!("run {run:2}: {speed:>12.0} commands per second");
        speeds.push(speed);
    }

    speeds.sort_by(f64::total_cmp);
    // With an even number of runs, the median is halfway between the middle two.
    let median = (speeds[(RUNS - 1) / 2] + speeds[RUNS / 2]) / 2.0;
    println!(
        "median: {median:>12.0} commands per second, {:.1} ns per command ({} commands)",
        1e9 / median,
        commands.len()
    );

    let mut times = time_each(&commands);
    times.sort_unstable();
    // `share` is out of 10,000, so 9,990 is the time that 99.9% of commands beat.
    let at = |share: usize| times[(times.len() - 1) * share / 10_000];
    println!(
        "one command: half {} ns, 99% {} ns, 99.9% {} ns, 99.99% {} ns",
        at(5_000),
        at(9_900),
        at(9_990),
        at(9_999)
    );
    Ok(())
}

/// Times every command by itself, in nanoseconds. Reading the clock is included, so compare these only with each other.
fn time_each(commands: &[Command]) -> Vec<u64> {
    let mut book = OrderBook::new();
    let mut events = Vec::new();
    let mut times = Vec::with_capacity(commands.len());
    for command in commands {
        events.clear();
        let start = Instant::now();
        book.execute(*command, &mut events);
        black_box(&events);
        times.push(start.elapsed().as_nanos() as u64);
    }
    times
}

/// Runs every command through a new book and returns commands per second.
fn time_once(commands: &[Command]) -> f64 {
    let mut book = OrderBook::new();
    let mut events = Vec::new();

    let start = Instant::now();
    for command in commands {
        events.clear();
        book.execute(*command, &mut events);
        // Stops the compiler from skipping work whose result is never used.
        black_box(&events);
    }
    let elapsed = start.elapsed();

    commands.len() as f64 / elapsed.as_secs_f64()
}
