//! Prints repeatable random orders in the file format: `generate <seed> <count> [busy]`.
//!
//! `busy` makes a deep book where most orders are cancelled.

use std::io::{self, BufWriter, Write};
use std::process::ExitCode;

use exchange::generator::{busy_commands, commands, to_line};
use exchange::types::Command;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (numbers, busy) = match args.as_slice() {
        [numbers @ .., last] if last == "busy" => (numbers, true),
        numbers => (numbers, false),
    };
    let numbers = match numbers {
        [seed, count] => seed.parse::<u64>().ok().zip(count.parse::<usize>().ok()),
        _ => None,
    };
    let Some((seed, count)) = numbers else {
        eprintln!("usage: generate <seed> <count> [busy]");
        return ExitCode::FAILURE;
    };

    let commands = if busy {
        busy_commands(seed, count)
    } else {
        commands(seed, count)
    };
    match print_commands(&commands) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("could not write the orders: {error}");
            ExitCode::FAILURE
        }
    }
}

fn print_commands(commands: &[Command]) -> io::Result<()> {
    let mut out = BufWriter::new(io::stdout().lock());
    for command in commands {
        writeln!(out, "{}", to_line(command))?;
    }
    out.flush()
}
