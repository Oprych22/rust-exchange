//! Web market, task 2: cash and shares. Run with `cargo test --test market2_accounts`.

use exchange::accounts::{Cash, Shares};
use exchange::types::{Price, Quantity, Refusal, Side};

/// £10,000, and 100 shares of a stock.
fn start() -> (Cash, Shares) {
    (Cash::new(1_000_000), Shares::new(100))
}

#[test]
fn buying_sets_cash_aside() {
    let (mut cash, mut shares) = start();
    assert_eq!(
        cash.hold(&mut shares, Side::Buy, Price(9_950), Quantity(10)),
        Ok(())
    );
    assert_eq!((cash.free, cash.held), (900_500, 99_500));
    assert_eq!((shares.free, shares.held), (100, 0));
}

#[test]
fn selling_sets_shares_aside() {
    let (mut cash, mut shares) = start();
    assert_eq!(
        cash.hold(&mut shares, Side::Sell, Price(9_950), Quantity(30)),
        Ok(())
    );
    assert_eq!((shares.free, shares.held), (70, 30));
    assert_eq!((cash.free, cash.held), (1_000_000, 0));
}

#[test]
fn can_use_everything() {
    let (mut cash, mut shares) = start();
    assert_eq!(
        cash.hold(&mut shares, Side::Buy, Price(10_000), Quantity(100)),
        Ok(())
    );
    assert_eq!(
        cash.hold(&mut shares, Side::Sell, Price(10_000), Quantity(100)),
        Ok(())
    );
    assert_eq!((cash.free, shares.free), (0, 0));
}

#[test]
fn cannot_hold_more_than_is_free() {
    let (mut cash, mut shares) = start();
    assert_eq!(
        cash.hold(&mut shares, Side::Buy, Price(10_000), Quantity(101)),
        Err(Refusal::NotEnoughCash)
    );
    assert_eq!(
        cash.hold(&mut shares, Side::Sell, Price(10_000), Quantity(101)),
        Err(Refusal::NotEnoughShares)
    );
    assert_eq!((cash, shares), start());
}

#[test]
fn held_cash_cannot_be_used_twice() {
    let (mut cash, mut shares) = start();
    assert_eq!(
        cash.hold(&mut shares, Side::Buy, Price(10_000), Quantity(60)),
        Ok(())
    );
    assert_eq!(
        cash.hold(&mut shares, Side::Buy, Price(10_000), Quantity(60)),
        Err(Refusal::NotEnoughCash)
    );
}

#[test]
fn huge_orders_are_refused() {
    let (mut cash, mut shares) = start();
    for side in [Side::Buy, Side::Sell] {
        assert_eq!(
            cash.hold(&mut shares, side, Price(u64::MAX), Quantity(2)),
            Err(Refusal::TooLarge)
        );
    }
    assert_eq!((cash, shares), start());
}

#[test]
fn release_undoes_hold() {
    for side in [Side::Buy, Side::Sell] {
        let (mut cash, mut shares) = start();
        assert_eq!(
            cash.hold(&mut shares, side, Price(9_950), Quantity(10)),
            Ok(())
        );
        cash.release(&mut shares, side, Price(9_950), Quantity(10));
        assert_eq!((cash, shares), start());
    }
}

#[test]
fn buying_below_the_limit_returns_the_difference() {
    let (mut cash, mut shares) = start();
    assert_eq!(
        cash.hold(&mut shares, Side::Buy, Price(10_000), Quantity(10)),
        Ok(())
    );
    cash.bought(&mut shares, Price(10_000), Price(9_900), Quantity(10));
    assert_eq!((cash.free, cash.held), (901_000, 0));
    assert_eq!((shares.free, shares.held), (110, 0));
}

#[test]
fn selling_pays_the_traded_price() {
    let (mut cash, mut shares) = start();
    assert_eq!(
        cash.hold(&mut shares, Side::Sell, Price(10_000), Quantity(10)),
        Ok(())
    );
    cash.sold(&mut shares, Price(10_050), Quantity(10));
    assert_eq!((cash.free, cash.held), (1_100_500, 0));
    assert_eq!((shares.free, shares.held), (90, 0));
}

#[test]
fn shares_are_separate_and_cash_is_not() {
    let (mut cash, mut a) = start();
    let mut b = Shares::new(100);
    assert_eq!(
        cash.hold(&mut a, Side::Sell, Price(1), Quantity(100)),
        Ok(())
    );
    assert_eq!(
        cash.hold(&mut b, Side::Sell, Price(1), Quantity(100)),
        Ok(())
    );
    assert_eq!(
        cash.hold(&mut a, Side::Buy, Price(10_000), Quantity(60)),
        Ok(())
    );
    assert_eq!(
        cash.hold(&mut b, Side::Buy, Price(10_000), Quantity(60)),
        Err(Refusal::NotEnoughCash)
    );
    cash.sold(&mut b, Price(1), Quantity(100));
    assert_eq!((a.held, b.held), (100, 0));
}
