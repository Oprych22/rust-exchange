//! Bots, task 1: how each habit decides. Run with `cargo test -p market-server --test habits`.

use std::collections::BTreeSet;

use exchange::generator::Random;
use exchange::types::{Price, Side};
use market_server::habits::{CoinToss, Dips, Habit, Plan, Seen, Trend};

const TREND: Trend = Trend { smallest_move: 5 };
const DIPS: Dips = Dips { smallest_move: 5 };

/// `count` trades at £100.00, then one at `last`.
fn steady_then(count: usize, last: u64) -> Vec<Price> {
    let mut trades = vec![Price(10_000); count];
    trades.push(Price(last));
    trades
}

fn decide(habit: &dyn Habit, bid: u64, offer: u64, trades: &[Price]) -> Option<Plan> {
    let seen = Seen {
        bid: Some(Price(bid)),
        offer: Some(Price(offer)),
        trades,
    };
    habit.decide(&seen, &mut Random::new(1))
}

/// The side and price it chooses with a bid of £99.95 and an offer of £100.05.
fn choice(habit: &dyn Habit, trades: &[Price]) -> Option<(Side, u64)> {
    decide(habit, 9_995, 10_005, trades).map(|plan| (plan.side, plan.price.0))
}

#[test]
fn a_coin_toss_does_both() {
    let mut random = Random::new(1);
    let seen = Seen {
        bid: Some(Price(9_995)),
        offer: Some(Price(10_005)),
        trades: &[],
    };
    let plans: Vec<Plan> = (0..100)
        .map(|_| CoinToss.decide(&seen, &mut random).unwrap())
        .collect();

    let buys = |plan: &&Plan| plan.side == Side::Buy;
    assert!(plans.iter().filter(buys).count() > 20);
    assert!(plans.iter().filter(buys).count() < 80);
    for plan in &plans {
        let price = if plan.side == Side::Buy {
            10_005
        } else {
            9_995
        };
        assert_eq!(plan.price, Price(price));
    }
    let quantities: BTreeSet<u32> = plans.iter().map(|plan| plan.quantity.0).collect();
    assert_eq!(quantities, BTreeSet::from([1, 2, 3, 4, 5]));
}

#[test]
fn trend_follows() {
    assert_eq!(
        choice(&TREND, &steady_then(10, 10_005)),
        Some((Side::Buy, 10_005))
    );
    assert_eq!(
        choice(&TREND, &steady_then(10, 9_995)),
        Some((Side::Sell, 9_995))
    );
    assert_eq!(
        choice(&TREND, &steady_then(10, 10_004)),
        None,
        "too small a move"
    );
    assert_eq!(
        choice(&TREND, &steady_then(9, 10_005)),
        None,
        "too few trades"
    );
}

#[test]
fn trend_looks_back_ten_trades_only() {
    let mut trades = vec![Price(9_000)];
    trades.extend([Price(10_000); 11]);
    assert_eq!(choice(&TREND, &trades), None);
}

#[test]
fn dips_goes_the_other_way() {
    assert_eq!(
        choice(&DIPS, &steady_then(19, 9_980)),
        Some((Side::Buy, 9_996))
    );
    assert_eq!(
        choice(&DIPS, &steady_then(19, 10_020)),
        Some((Side::Sell, 10_004))
    );
    assert_eq!(choice(&DIPS, &steady_then(19, 10_000)), None, "no move");
    assert_eq!(
        choice(&DIPS, &steady_then(18, 9_980)),
        None,
        "too few trades"
    );
}

/// A penny better would trade at once, so it joins the best price instead.
#[test]
fn dips_waits_its_turn() {
    let after = |last| {
        decide(&DIPS, 9_999, 10_000, &steady_then(19, last)).map(|plan| (plan.side, plan.price.0))
    };
    assert_eq!(after(9_980), Some((Side::Buy, 9_999)));
    assert_eq!(after(10_020), Some((Side::Sell, 10_000)));
}

#[test]
fn nothing_to_go_on() {
    let mut random = Random::new(1);
    let nothing = Seen {
        bid: None,
        offer: None,
        trades: &[],
    };
    for habit in [&CoinToss as &dyn Habit, &TREND, &DIPS] {
        for _ in 0..20 {
            assert_eq!(
                habit.decide(&nothing, &mut random),
                None,
                "{}",
                habit.name()
            );
        }
    }
}
