//! Step 3: matching. Run with `cargo test --test step3_matching`.
//!
//! Best price first, then earliest order. A trade happens at the waiting order's price.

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

fn accepted(id: u64) -> Event {
    Event::Accepted { id: OrderId(id) }
}

/// `taker` just arrived, `maker` was waiting.
fn traded(taker: u64, maker: u64, price: u64, quantity: u32) -> Event {
    Event::Traded {
        taker: OrderId(taker),
        maker: OrderId(maker),
        price: Price(price),
        quantity: Quantity(quantity),
    }
}

#[test]
fn spec_example() {
    let mut book = OrderBook::new();
    limit(&mut book, 1, Side::Sell, 101, 5);
    limit(&mut book, 2, Side::Sell, 100, 5);

    let events = limit(&mut book, 3, Side::Buy, 101, 8);

    assert_eq!(
        events,
        vec![accepted(3), traded(3, 2, 100, 5), traded(3, 1, 101, 3)]
    );
    assert_eq!(book.quantity_at(Side::Sell, Price(101)), 2);
    assert_eq!(book.best_bid(), None);
}

#[test]
fn spec_example_mirrored() {
    let mut book = OrderBook::new();
    limit(&mut book, 1, Side::Buy, 100, 5);
    limit(&mut book, 2, Side::Buy, 101, 5);

    let events = limit(&mut book, 3, Side::Sell, 100, 8);

    assert_eq!(
        events,
        vec![accepted(3), traded(3, 2, 101, 5), traded(3, 1, 100, 3)]
    );
    assert_eq!(book.quantity_at(Side::Buy, Price(100)), 2);
    assert_eq!(book.best_ask(), None);
}

#[test]
fn earliest_order_first() {
    let mut book = OrderBook::new();
    limit(&mut book, 1, Side::Sell, 100, 5);
    limit(&mut book, 2, Side::Sell, 100, 5);

    let events = limit(&mut book, 3, Side::Buy, 100, 6);

    assert_eq!(
        events,
        vec![accepted(3), traded(3, 1, 100, 5), traded(3, 2, 100, 1)]
    );
}

#[test]
fn partly_filled_order_keeps_its_place() {
    let mut book = OrderBook::new();
    limit(&mut book, 1, Side::Sell, 100, 5);
    limit(&mut book, 2, Side::Sell, 100, 5);

    let first = limit(&mut book, 3, Side::Buy, 100, 2);
    let second = limit(&mut book, 4, Side::Buy, 100, 4);

    assert_eq!(first, vec![accepted(3), traded(3, 1, 100, 2)]);
    assert_eq!(
        second,
        vec![accepted(4), traded(4, 1, 100, 3), traded(4, 2, 100, 1)]
    );
}

#[test]
fn prices_that_do_not_cross_do_not_trade() {
    let mut book = OrderBook::new();

    let sell = limit(&mut book, 1, Side::Sell, 101, 5);
    let buy = limit(&mut book, 2, Side::Buy, 100, 5);

    assert_eq!(sell, vec![accepted(1)]);
    assert_eq!(buy, vec![accepted(2)]);
    assert_eq!(book.best_ask(), Some(Price(101)));
    assert_eq!(book.best_bid(), Some(Price(100)));
}

#[test]
fn unfilled_part_waits() {
    let mut book = OrderBook::new();
    limit(&mut book, 1, Side::Sell, 100, 3);

    let events = limit(&mut book, 2, Side::Buy, 100, 5);

    assert_eq!(events, vec![accepted(2), traded(2, 1, 100, 3)]);
    assert_eq!(book.best_bid(), Some(Price(100)));
    assert_eq!(book.quantity_at(Side::Buy, Price(100)), 2);
    assert_eq!(book.best_ask(), None);
}

#[test]
fn emptied_price_disappears() {
    let mut book = OrderBook::new();
    limit(&mut book, 1, Side::Sell, 100, 5);
    limit(&mut book, 2, Side::Sell, 101, 5);

    limit(&mut book, 3, Side::Buy, 100, 5);

    assert_eq!(book.best_ask(), Some(Price(101)));
    assert_eq!(book.order_count(), 1);
}
