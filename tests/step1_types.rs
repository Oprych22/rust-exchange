//! Step 1: the types. Run with `cargo test --test step1_types`.

use std::collections::HashMap;

use exchange::types::{Event, OrderId, Price, Quantity, Side};

#[test]
fn prices_can_be_compared() {
    assert!(Price(100) < Price(101));
}

#[test]
fn ids_can_be_map_keys() {
    let mut names = HashMap::new();
    names.insert(OrderId(1), "first");

    // A new OrderId with the same number must find the same entry.
    assert_eq!(names.get(&OrderId(1)), Some(&"first"));
    assert_eq!(names.get(&OrderId(2)), None);
}

#[test]
fn values_can_be_copied() {
    let price = Price(100);
    let quantity = Quantity(5);
    let id = OrderId(1);
    let side = Side::Buy;

    let price_copy = price;
    let quantity_copy = quantity;
    let id_copy = id;
    let side_copy = side;

    // Using the originals again only compiles if they were copied, not moved.
    assert_eq!(price, price_copy);
    assert_eq!(quantity, quantity_copy);
    assert_eq!(id, id_copy);
    assert_eq!(side, side_copy);
}

#[test]
fn events_can_be_compared_and_printed() {
    let trade = |quantity| Event::Traded {
        taker: OrderId(3),
        maker: OrderId(2),
        price: Price(100),
        quantity: Quantity(quantity),
    };

    assert_eq!(trade(5), trade(5));
    assert_ne!(trade(5), trade(4));
    assert!(format!("{:?}", trade(5)).contains("Traded"));
}
