//! Step 5: reading orders from text. Run with `cargo test --test step5_reader`.

use exchange::reader::{LineError, ParseError, parse_line, read_commands};
use exchange::types::{Command, OrderId, Price, Quantity, Side};

#[test]
fn reads_each_command() {
    assert_eq!(
        parse_line("B,3,101,8"),
        Ok(Command::Limit {
            id: OrderId(3),
            side: Side::Buy,
            price: Price(101),
            quantity: Quantity(8),
        })
    );
    assert_eq!(
        parse_line("S,4,102,1"),
        Ok(Command::Limit {
            id: OrderId(4),
            side: Side::Sell,
            price: Price(102),
            quantity: Quantity(1),
        })
    );
    assert_eq!(parse_line("C,3"), Ok(Command::Cancel { id: OrderId(3) }));
}

#[test]
fn rejects_bad_lines() {
    let bad_number = |text: &str| Err(ParseError::BadNumber(text.to_string()));
    let wrong_count = |expected, found| Err(ParseError::WrongFieldCount { expected, found });

    assert_eq!(
        parse_line("X,1"),
        Err(ParseError::UnknownCommand("X".to_string()))
    );
    assert_eq!(parse_line("B,1,100"), wrong_count(4, 3));
    assert_eq!(parse_line("C,1,2"), wrong_count(2, 3));
    assert_eq!(parse_line("B,1,-5,2"), bad_number("-5"));
    assert_eq!(parse_line("B,1,1.5,2"), bad_number("1.5"));
    // One more than the largest quantity.
    assert_eq!(parse_line("B,1,100,4294967296"), bad_number("4294967296"));
}

#[test]
fn reports_the_line_number() {
    let error = read_commands("B,1,100,5\n\nX,1\n").unwrap_err();

    assert_eq!(
        error,
        LineError {
            line: 3,
            error: ParseError::UnknownCommand("X".to_string()),
        }
    );
    assert!(error.to_string().contains("line 3"), "{error}");
}

#[test]
fn accepts_windows_endings_and_blank_lines() {
    let commands = read_commands("B,1,100,5\r\n\r\nC,1\r\n").unwrap();

    assert_eq!(commands.len(), 2);
    assert_eq!(commands[1], Command::Cancel { id: OrderId(1) });
}

#[test]
fn empty_file_is_no_commands() {
    assert_eq!(read_commands(""), Ok(vec![]));
}
