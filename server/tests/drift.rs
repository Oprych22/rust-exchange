//! Bots, task 3: prices that drift. Run with `cargo test -p market-server --test drift`.

use exchange::generator::Random;
use exchange::types::StockId;
use market_server::drift::Drift;
use market_server::stocks::STOCKS;

#[test]
fn moves_a_penny_at_a_time_in_spells() {
    let (mut drift, mut random) = (Drift::new(), Random::new(1));
    let mut steps = Vec::new();
    let mut before = 0;
    for _ in 0..3_000 {
        // Three turns in four leave the price alone, so that many bots do not make it rush about.
        for _ in 0..3 {
            drift.turn(StockId(3), &mut random);
            assert_eq!(drift.moved()[3], before);
        }
        drift.turn(StockId(3), &mut random);
        let now = drift.moved()[3];
        steps.push(now - before);
        before = now;
    }
    for step in [-1, 0, 1] {
        let count = steps.iter().filter(|other| **other == step).count();
        assert!((600..1_400).contains(&count), "{count} steps of {step}");
    }
    assert!(steps.iter().all(|step| step.abs() <= 1));
    // One step in ten may change direction, and a third of those keep it.
    let changes = steps.windows(2).filter(|pair| pair[0] != pair[1]).count();
    assert!((120..280).contains(&changes), "{changes} changes");
    // The other stocks have not had a turn.
    let others = drift.moved().iter().enumerate();
    assert!(
        others
            .filter(|(stock, _)| *stock != 3)
            .all(|(_, moved)| *moved == 0)
    );
}

#[test]
fn never_goes_further_than_half_the_opening_price() {
    let most = STOCKS[2].opening.0 as i64 / 2;
    let mut furthest = 0;
    for seed in 0..20 {
        let (mut drift, mut random) = (Drift::new(), Random::new(seed));
        for _ in 0..800_000 {
            drift.turn(StockId(2), &mut random);
            furthest = furthest.max(drift.moved()[2].abs());
        }
    }
    assert_eq!(furthest, most, "it gets there and stops");
}
