//! Step 4: cancels and rejections. Run with `cargo test --test step4_cancels`.
//!
//! A rejected command gives only `Rejected` and leaves the book unchanged.

use exchange::book::OrderBook;
use exchange::types::{Command, Event, OrderId, Price, Quantity, RejectReason, Side};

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

/// Sends one cancel to the book and returns the events it caused.
fn cancel(book: &mut OrderBook, id: u64) -> Vec<Event> {
    let mut events = Vec::new();
    book.execute(Command::Cancel { id: OrderId(id) }, &mut events);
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

/// `quantity` is what was left when the order was cancelled.
fn cancelled(id: u64, quantity: u32) -> Event {
    Event::Cancelled {
        id: OrderId(id),
        quantity: Quantity(quantity),
    }
}

fn rejected(id: u64, reason: RejectReason) -> Event {
    Event::Rejected {
        id: OrderId(id),
        reason,
    }
}

#[test]
fn cancel_removes_the_order() {
    let mut book = OrderBook::new();
    limit(&mut book, 1, Side::Buy, 100, 5);

    let events = cancel(&mut book, 1);

    assert_eq!(events, vec![cancelled(1, 5)]);
    assert_eq!(book.best_bid(), None);
    assert_eq!(book.quantity_at(Side::Buy, Price(100)), 0);
    assert_eq!(book.order_count(), 0);
}

#[test]
fn cancel_after_part_fill_reports_what_is_left() {
    let mut book = OrderBook::new();
    limit(&mut book, 1, Side::Sell, 100, 5);
    limit(&mut book, 2, Side::Buy, 100, 2);

    let events = cancel(&mut book, 1);

    assert_eq!(events, vec![cancelled(1, 3)]);
    assert_eq!(book.best_ask(), None);
}

#[test]
fn cancel_in_the_middle_keeps_the_order_of_the_rest() {
    let mut book = OrderBook::new();
    limit(&mut book, 1, Side::Sell, 100, 5);
    limit(&mut book, 2, Side::Sell, 100, 5);
    limit(&mut book, 3, Side::Sell, 100, 5);

    let cancel_events = cancel(&mut book, 2);
    let buy_events = limit(&mut book, 4, Side::Buy, 100, 10);

    assert_eq!(cancel_events, vec![cancelled(2, 5)]);
    assert_eq!(
        buy_events,
        vec![accepted(4), traded(4, 1, 100, 5), traded(4, 3, 100, 5)]
    );
}

#[test]
fn cancel_of_unknown_or_filled_id_is_rejected() {
    let mut book = OrderBook::new();

    let never_seen = cancel(&mut book, 9);

    limit(&mut book, 1, Side::Sell, 100, 5);
    limit(&mut book, 2, Side::Buy, 100, 5);
    let already_filled = cancel(&mut book, 1);

    assert_eq!(never_seen, vec![rejected(9, RejectReason::UnknownId)]);
    assert_eq!(already_filled, vec![rejected(1, RejectReason::UnknownId)]);
}

#[test]
fn zero_price_and_zero_quantity_are_rejected() {
    let mut book = OrderBook::new();

    let zero_price = limit(&mut book, 1, Side::Buy, 0, 5);
    let zero_quantity = limit(&mut book, 2, Side::Buy, 100, 0);
    let both_zero = limit(&mut book, 3, Side::Buy, 0, 0);

    assert_eq!(zero_price, vec![rejected(1, RejectReason::ZeroPrice)]);
    assert_eq!(zero_quantity, vec![rejected(2, RejectReason::ZeroQuantity)]);
    // The price is checked first.
    assert_eq!(both_zero, vec![rejected(3, RejectReason::ZeroPrice)]);
    assert_eq!(book.best_bid(), None);
    assert_eq!(book.order_count(), 0);
}

#[test]
fn waiting_id_cannot_be_reused() {
    let mut book = OrderBook::new();
    limit(&mut book, 1, Side::Buy, 100, 5);

    let events = limit(&mut book, 1, Side::Buy, 101, 7);

    assert_eq!(events, vec![rejected(1, RejectReason::DuplicateId)]);
    assert_eq!(book.best_bid(), Some(Price(100)));
    assert_eq!(book.quantity_at(Side::Buy, Price(100)), 5);
    assert_eq!(book.order_count(), 1);
}

#[test]
fn finished_id_can_be_reused() {
    let mut book = OrderBook::new();

    // Id 1 is filled, then used again.
    limit(&mut book, 1, Side::Sell, 100, 5);
    limit(&mut book, 2, Side::Buy, 100, 5);
    let after_fill = limit(&mut book, 1, Side::Sell, 100, 5);

    // Now id 1 is cancelled, then used again.
    cancel(&mut book, 1);
    let after_cancel = limit(&mut book, 1, Side::Sell, 100, 5);

    assert_eq!(after_fill, vec![accepted(1)]);
    assert_eq!(after_cancel, vec![accepted(1)]);
    assert_eq!(book.order_count(), 1);
}
