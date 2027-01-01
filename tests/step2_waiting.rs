//! Step 2: orders that wait in the book. Run with `cargo test --test step2_waiting`.
//!
//! No order here meets another one, so nothing trades yet.

use exchange::book::OrderBook;
use exchange::types::{Command, Event, OrderId, Price, Quantity, Side};

/// Sends one limit order to the book and returns the events it caused.
fn limit(book: &mut OrderBook, id: u64, side: Side, price: u64, quantity: u32) -> Vec<Event> {
    let mut events = Vec::new();
    let command = Command::Limit {
        id: OrderId(id),
        side,
        price: Price(price),
        quantity: Quantity(quantity),
    };
    book.execute(command, &mut events);
    events
}

#[test]
fn new_book_is_empty() {
    let book = OrderBook::new();

    assert_eq!(book.best_bid(), None);
    assert_eq!(book.best_ask(), None);
    assert_eq!(book.order_count(), 0);
}

#[test]
fn waiting_order_is_accepted() {
    let mut book = OrderBook::new();

    let events = limit(&mut book, 1, Side::Buy, 100, 5);

    assert_eq!(events, vec![Event::Accepted { id: OrderId(1) }]);
    assert_eq!(book.best_bid(), Some(Price(100)));
    assert_eq!(book.quantity_at(Side::Buy, Price(100)), 5);
    assert_eq!(book.order_count(), 1);
}

#[test]
fn best_prices_are_highest_buy_and_lowest_sell() {
    let mut book = OrderBook::new();

    limit(&mut book, 1, Side::Buy, 98, 1);
    limit(&mut book, 2, Side::Buy, 99, 1);
    limit(&mut book, 3, Side::Buy, 97, 1);
    limit(&mut book, 4, Side::Sell, 103, 1);
    limit(&mut book, 5, Side::Sell, 101, 1);
    limit(&mut book, 6, Side::Sell, 102, 1);

    assert_eq!(book.best_bid(), Some(Price(99)));
    assert_eq!(book.best_ask(), Some(Price(101)));
}

#[test]
fn same_price_adds_up() {
    let mut book = OrderBook::new();

    limit(&mut book, 1, Side::Buy, 100, 5);
    limit(&mut book, 2, Side::Buy, 100, 7);

    assert_eq!(book.quantity_at(Side::Buy, Price(100)), 12);
}

#[test]
fn huge_quantities_do_not_overflow() {
    let mut book = OrderBook::new();

    limit(&mut book, 1, Side::Buy, 100, u32::MAX);
    limit(&mut book, 2, Side::Buy, 100, u32::MAX);

    assert_eq!(book.quantity_at(Side::Buy, Price(100)), 2 * u32::MAX as u64);
}
