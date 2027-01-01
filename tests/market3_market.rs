//! Web market, task 3: people, their orders and the book together. Run with `cargo test --test market3_market`.

use exchange::accounts::Account;
use exchange::market::{Market, OpenOrder, Placed, Trade};
use exchange::types::{OrderId, Price, Quantity, Refusal, Side, StockId, TraderId};

const A: StockId = StockId(0);
const B: StockId = StockId(1);

/// Places an order in stock A.
fn place(
    market: &mut Market,
    trader: TraderId,
    side: Side,
    price: u64,
    quantity: u32,
) -> Result<Placed, Refusal> {
    market.place(trader, A, side, Price(price), Quantity(quantity))
}

/// (free cash, held cash, free shares of A, held shares of A)
fn amounts(market: &Market, trader: TraderId) -> (u64, u64, u64, u64) {
    let account = market.view(trader).expect("trader exists").account;
    (
        account.free_cash,
        account.held_cash,
        account.shares[0].free,
        account.shares[0].held,
    )
}

fn ann_and_bob() -> (Market, TraderId, TraderId) {
    let mut market = Market::new(2);
    let ann = market.add_trader("Ann", 1_000_000, 100).unwrap();
    let bob = market.add_trader("Bob", 1_000_000, 100).unwrap();
    (market, ann, bob)
}

#[test]
fn joining_gives_the_starting_amounts() {
    let mut market = Market::new(2);
    let ann = market.join("Ann").unwrap();
    let view = market.view(ann).unwrap();
    assert_eq!(view.account, Account::new(1_000_000, 20, 2));
    assert_eq!(view.orders, []);
    assert_eq!(market.last_price(A), None);
    assert_eq!(market.view(TraderId(999)), None);
}

#[test]
fn names_are_trimmed() {
    let mut market = Market::new(2);
    let sam = market.join("  Sam ").unwrap();
    assert_eq!(market.view(sam).unwrap().name, "Sam");
}

#[test]
fn bad_names_are_refused() {
    let mut market = Market::new(2);
    for name in ["", "a", "    ", " a ", "Sam\nSmith", &"a".repeat(21)] {
        assert_eq!(market.join(name), Err(Refusal::BadName), "{name:?}");
    }
    // Length is counted in characters, not bytes: these are 40 bytes.
    assert!(market.join(&"é".repeat(20)).is_ok());
}

#[test]
fn names_are_unique_ignoring_case() {
    let mut market = Market::new(2);
    market.join("Sam").unwrap();
    assert_eq!(market.join(" sAM "), Err(Refusal::NameTaken));
}

#[test]
fn the_1001st_person_is_refused() {
    let mut market = Market::new(2);
    market.add_trader("Market maker", 1, 1).unwrap();
    for number in 0..1_000 {
        market.join(&format!("person {number}")).unwrap();
    }
    assert_eq!(market.join("one more"), Err(Refusal::MarketFull));
}

#[test]
fn a_trade_moves_cash_and_shares() {
    let (mut market, ann, bob) = ann_and_bob();
    let sell = place(&mut market, ann, Side::Sell, 10_000, 10).unwrap();
    assert_eq!(sell.trades, []);
    let buy = place(&mut market, bob, Side::Buy, 10_050, 10).unwrap();
    assert_ne!(sell.order, buy.order);
    assert_eq!(
        buy.trades,
        [Trade {
            number: 1,
            stock: A,
            price: Price(10_000),
            quantity: Quantity(10),
            buyer: bob,
            seller: ann,
        }]
    );
    assert_eq!(amounts(&market, ann), (1_100_000, 0, 90, 0));
    assert_eq!(amounts(&market, bob), (900_000, 0, 110, 0));
    assert_eq!(market.view(ann).unwrap().orders, []);
    assert_eq!(market.last_price(A), Some(Price(10_000)));
}

#[test]
fn the_unfilled_part_stays_set_aside() {
    let (mut market, ann, bob) = ann_and_bob();
    place(&mut market, ann, Side::Sell, 9_900, 4).unwrap();
    let buy = place(&mut market, bob, Side::Buy, 10_000, 10).unwrap();
    assert_eq!(amounts(&market, bob), (900_400, 60_000, 104, 0));
    assert_eq!(
        market.view(bob).unwrap().orders,
        [OpenOrder {
            id: buy.order,
            stock: A,
            side: Side::Buy,
            price: Price(10_000),
            left: Quantity(6),
        }]
    );
    assert_eq!(market.best_prices(A, Side::Buy, 10), [(Price(10_000), 6)]);
}

#[test]
fn one_order_can_trade_with_several_people() {
    let (mut market, ann, bob) = ann_and_bob();
    let cat = market.add_trader("Cat", 1_000_000, 100).unwrap();
    place(&mut market, ann, Side::Sell, 10_000, 5).unwrap();
    place(&mut market, cat, Side::Sell, 10_010, 5).unwrap();
    let buy = place(&mut market, bob, Side::Buy, 10_010, 8).unwrap();

    let trades: Vec<_> = buy
        .trades
        .iter()
        .map(|t| (t.number, t.price.0, t.quantity.0, t.seller))
        .collect();
    assert_eq!(trades, [(1, 10_000, 5, ann), (2, 10_010, 3, cat)]);
    assert_eq!(amounts(&market, ann), (1_050_000, 0, 95, 0));
    assert_eq!(amounts(&market, cat), (1_030_030, 0, 95, 2));
    assert_eq!(amounts(&market, bob), (919_970, 0, 108, 0));
}

#[test]
fn cancelling_returns_what_is_left() {
    let (mut market, ann, bob) = ann_and_bob();
    place(&mut market, ann, Side::Sell, 9_900, 4).unwrap();
    let buy = place(&mut market, bob, Side::Buy, 10_000, 10).unwrap();
    assert_eq!(market.cancel(bob, buy.order), Ok(Quantity(6)));
    assert_eq!(amounts(&market, bob), (960_400, 0, 104, 0));
    assert_eq!(market.view(bob).unwrap().orders, []);
    assert_eq!(market.best_prices(A, Side::Buy, 10), []);
}

#[test]
fn cannot_cancel_someone_elses_order() {
    let (mut market, ann, bob) = ann_and_bob();
    let order = place(&mut market, ann, Side::Sell, 10_000, 5)
        .unwrap()
        .order;
    assert_eq!(market.cancel(bob, order), Err(Refusal::NotYourOrder));
    assert_eq!(amounts(&market, ann), (1_000_000, 0, 95, 5));

    place(&mut market, bob, Side::Buy, 10_000, 5).unwrap();
    assert_eq!(market.cancel(ann, order), Err(Refusal::NotYourOrder));
    assert_eq!(market.cancel(ann, OrderId(999)), Err(Refusal::NotYourOrder));
    assert_eq!(
        market.cancel(TraderId(999), order),
        Err(Refusal::UnknownTrader)
    );
}

#[test]
fn cannot_trade_with_yourself() {
    let (mut market, ann, bob) = ann_and_bob();
    let sell = place(&mut market, ann, Side::Sell, 10_000, 5)
        .unwrap()
        .order;
    assert_eq!(
        place(&mut market, ann, Side::Buy, 10_000, 1),
        Err(Refusal::WouldTradeWithYourself { order: sell })
    );
    assert!(place(&mut market, ann, Side::Buy, 9_999, 1).is_ok());

    let buy = place(&mut market, bob, Side::Buy, 9_000, 5).unwrap().order;
    assert_eq!(
        place(&mut market, bob, Side::Sell, 9_000, 1),
        Err(Refusal::WouldTradeWithYourself { order: buy })
    );
    assert!(place(&mut market, bob, Side::Sell, 10_001, 1).is_ok());
}

#[test]
fn the_51st_waiting_order_is_refused() {
    let (mut market, ann, _) = ann_and_bob();
    let first = place(&mut market, ann, Side::Buy, 100, 1).unwrap().order;
    for _ in 1..50 {
        place(&mut market, ann, Side::Buy, 100, 1).unwrap();
    }
    assert_eq!(
        place(&mut market, ann, Side::Buy, 100, 1),
        Err(Refusal::TooManyOrders)
    );
    market.cancel(ann, first).unwrap();
    assert!(place(&mut market, ann, Side::Buy, 100, 1).is_ok());
}

#[test]
fn refusals_change_nothing() {
    let (mut market, ann, bob) = ann_and_bob();
    let order = place(&mut market, ann, Side::Sell, 10_000, 5)
        .unwrap()
        .order;
    for _ in 0..50 {
        place(&mut market, bob, Side::Buy, 100, 1).unwrap();
    }
    let state = |market: &Market| {
        (
            market.view(ann),
            market.view(bob),
            market.best_prices(A, Side::Buy, 100),
            market.best_prices(A, Side::Sell, 100),
            market.last_price(A),
        )
    };
    let before = state(&market);

    let own = Refusal::WouldTradeWithYourself { order };
    let nobody = TraderId(999);
    for (trader, side, price, quantity, reason) in [
        (nobody, Side::Buy, 100, 1, Refusal::UnknownTrader),
        (ann, Side::Buy, 0, 1, Refusal::ZeroPrice),
        (ann, Side::Buy, 100, 0, Refusal::ZeroQuantity),
        (bob, Side::Buy, 100, 1, Refusal::TooManyOrders),
        (ann, Side::Buy, 10_000, 1, own),
        (ann, Side::Buy, 9_999, 101, Refusal::NotEnoughCash),
        (ann, Side::Sell, 10_000, 96, Refusal::NotEnoughShares),
        (ann, Side::Sell, u64::MAX, 2, Refusal::TooLarge),
    ] {
        assert_eq!(
            place(&mut market, trader, side, price, quantity),
            Err(reason)
        );
        assert_eq!(state(&market), before, "after {reason:?}");
    }
}

#[test]
fn stocks_trade_separately() {
    let (mut market, ann, bob) = ann_and_bob();
    let one = Quantity(1);
    market.place(ann, A, Side::Sell, Price(100), one).unwrap();
    let buy = market.place(bob, B, Side::Buy, Price(100), one).unwrap();
    assert_eq!(buy.trades, []);
    assert_eq!(market.best_prices(A, Side::Sell, 10), [(Price(100), 1)]);
    assert_eq!(market.best_prices(B, Side::Sell, 10), []);

    let sell = market.place(ann, B, Side::Sell, Price(90), one).unwrap();
    assert_eq!((sell.trades[0].number, sell.trades[0].stock), (1, B));
    assert_eq!(market.last_price(A), None);
    assert_eq!(market.last_price(B), Some(Price(100)));
    let shares = market.view(bob).unwrap().account.shares;
    assert_eq!((shares[0].free, shares[1].free), (100, 101));
}

#[test]
fn limits_on_orders_are_for_each_stock() {
    let (mut market, ann, _) = ann_and_bob();
    let one = Quantity(1);
    for _ in 0..50 {
        market.place(ann, A, Side::Sell, Price(100), one).unwrap();
    }
    // Neither the full stock A nor the waiting sells in it get in the way of B.
    assert!(market.place(ann, B, Side::Buy, Price(100), one).is_ok());
}

#[test]
fn unknown_stocks_are_refused() {
    let (mut market, ann, _) = ann_and_bob();
    let before = market.view(ann);
    assert_eq!(
        market.place(ann, StockId(2), Side::Buy, Price(100), Quantity(1)),
        Err(Refusal::UnknownStock)
    );
    assert_eq!(market.view(ann), before);
}
