//! Web market, task 1: the best prices on each side. Run with `cargo test --test market1_prices`.

use exchange::book::OrderBook;
use exchange::types::{Command, OrderId, Price, Quantity, Side};

/// A book holding these orders, given as (price, quantity), all on one side so none of them trade.
fn book_with(side: Side, orders: &[(u64, u32)]) -> OrderBook {
    let mut book = OrderBook::new();
    let mut events = Vec::new();
    for (index, &(price, quantity)) in orders.iter().enumerate() {
        let command = Command::Limit {
            id: OrderId(index as u64 + 1),
            side,
            price: Price(price),
            quantity: Quantity(quantity),
        };
        book.execute(command, &mut events);
    }
    book
}

#[test]
fn empty_book_has_no_prices() {
    let book = OrderBook::new();
    assert_eq!(book.best_prices(Side::Buy, 10), []);
    assert_eq!(book.best_prices(Side::Sell, 10), []);
}

#[test]
fn buys_are_highest_first() {
    let book = book_with(Side::Buy, &[(98, 1), (100, 2), (99, 3)]);
    assert_eq!(
        book.best_prices(Side::Buy, 10),
        [(Price(100), 2), (Price(99), 3), (Price(98), 1)]
    );
}

#[test]
fn sells_are_lowest_first() {
    let book = book_with(Side::Sell, &[(103, 1), (101, 2), (102, 3)]);
    assert_eq!(
        book.best_prices(Side::Sell, 10),
        [(Price(101), 2), (Price(102), 3), (Price(103), 1)]
    );
}

#[test]
fn quantities_at_one_price_add_up() {
    let book = book_with(Side::Buy, &[(100, 5), (100, 7)]);
    assert_eq!(book.best_prices(Side::Buy, 10), [(Price(100), 12)]);
}

#[test]
fn stops_at_count() {
    let orders = [(96, 1), (97, 1), (98, 1), (99, 1), (100, 1)];
    let book = book_with(Side::Buy, &orders);
    assert_eq!(
        book.best_prices(Side::Buy, 2),
        [(Price(100), 1), (Price(99), 1)]
    );
    assert_eq!(book.best_prices(Side::Buy, 0), []);
}
