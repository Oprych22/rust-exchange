//! Turns text into commands, one per line: `B,id,price,quantity`, `S,id,price,quantity` or `C,id`.

use std::error::Error;
use std::fmt;
use std::str::FromStr;

use crate::types::{Command, OrderId, Price, Quantity, Side};

#[derive(Debug, PartialEq)]
pub enum ParseError {
    UnknownCommand(String),
    /// Counts every field, including the letter.
    WrongFieldCount {
        expected: usize,
        found: usize,
    },
    BadNumber(String),
}

/// A bad line and where it is. The first line is 1.
#[derive(Debug, PartialEq)]
pub struct LineError {
    pub line: usize,
    pub error: ParseError,
}

pub fn parse_line(line: &str) -> Result<Command, ParseError> {
    // The fields are `&str`: they point into `line`, so no text is copied.
    let fields: Vec<&str> = line.trim().split(',').collect();

    match fields[0] {
        "B" => parse_limit(Side::Buy, &fields),
        "S" => parse_limit(Side::Sell, &fields),
        "C" => {
            check_field_count(&fields, 2)?;
            Ok(Command::Cancel {
                id: OrderId(parse_number(fields[1])?),
            })
        }
        other => Err(ParseError::UnknownCommand(other.to_string())),
    }
}

/// Reads a whole file's text. Skips blank lines and stops at the first bad one.
pub fn read_commands(text: &str) -> Result<Vec<Command>, LineError> {
    let mut commands = Vec::new();

    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let command = parse_line(line).map_err(|error| LineError {
            line: index + 1,
            error,
        })?;
        commands.push(command);
    }

    Ok(commands)
}

fn parse_limit(side: Side, fields: &[&str]) -> Result<Command, ParseError> {
    check_field_count(fields, 4)?;
    Ok(Command::Limit {
        id: OrderId(parse_number(fields[1])?),
        side,
        price: Price(parse_number(fields[2])?),
        quantity: Quantity(parse_number(fields[3])?),
    })
}

fn check_field_count(fields: &[&str], expected: usize) -> Result<(), ParseError> {
    if fields.len() == expected {
        Ok(())
    } else {
        Err(ParseError::WrongFieldCount {
            expected,
            found: fields.len(),
        })
    }
}

/// `T` is worked out from where the result goes: `u64` for ids and prices, `u32` for quantities.
fn parse_number<T: FromStr>(text: &str) -> Result<T, ParseError> {
    text.parse()
        .map_err(|_| ParseError::BadNumber(text.to_string()))
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::UnknownCommand(text) => {
                write!(f, "unknown command {text:?}, expected B, S or C")
            }
            ParseError::WrongFieldCount { expected, found } => {
                write!(f, "expected {expected} fields, found {found}")
            }
            ParseError::BadNumber(text) => {
                write!(f, "{text:?} is not a whole number in the allowed range")
            }
        }
    }
}

impl fmt::Display for LineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.error)
    }
}

impl Error for ParseError {}
impl Error for LineError {}
