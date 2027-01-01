//! Public demo, task 1: how often someone may do something. Run with `cargo test -p market-server --test limiter`.
//!
//! The tests give the time themselves, so none of them waits.

use std::time::{Duration, Instant};

use market_server::limiter::Limiter;

const EVERY: Duration = Duration::from_millis(100);

/// Three at once, then one every 100 ms.
fn three(now: Instant) -> Limiter {
    Limiter::new(3, EVERY, now)
}

fn after(start: Instant, milliseconds: u64) -> Instant {
    start + Duration::from_millis(milliseconds)
}

/// Uses up all three.
fn used_up(start: Instant) -> Limiter {
    let mut limiter = three(start);
    for _ in 0..3 {
        assert!(limiter.allow(start));
    }
    limiter
}

#[test]
fn starts_full_then_refuses() {
    let start = Instant::now();
    let mut limiter = three(start);
    let answers = [(); 4].map(|()| limiter.allow(start));
    assert_eq!(answers, [true, true, true, false]);
}

#[test]
fn one_comes_back_at_a_time() {
    let start = Instant::now();
    let mut limiter = used_up(start);
    assert!(!limiter.allow(after(start, 99)));
    assert!(limiter.allow(after(start, 100)));
    assert!(!limiter.allow(after(start, 100)));
}

/// Asking too early must not start the wait again.
#[test]
fn part_of_a_wait_is_not_lost() {
    let start = Instant::now();
    let mut limiter = used_up(start);
    let answers = [50, 100, 150, 200].map(|time| limiter.allow(after(start, time)));
    assert_eq!(answers, [false, true, false, true]);
}

#[test]
fn never_saves_more_than_the_most() {
    let start = Instant::now();
    let mut limiter = used_up(start);
    let later = after(start, 3_600_000);
    let answers = [(); 4].map(|()| limiter.allow(later));
    assert_eq!(answers, [true, true, true, false]);
}

/// Two pages of one visitor can ask in a different order than they looked at the clock.
#[test]
fn time_going_backwards_is_harmless() {
    let start = Instant::now();
    let mut limiter = used_up(after(start, 50));
    assert!(!limiter.allow(start));
    assert!(!limiter.allow(after(start, 149)));
    assert!(limiter.allow(after(start, 150)));
}

#[test]
fn knows_when_it_is_full() {
    let start = Instant::now();
    let mut limiter = three(start);
    assert!(limiter.is_full(start));
    limiter.allow(start);
    assert!(!limiter.is_full(after(start, 99)));
    assert!(limiter.is_full(after(start, 100)));
}
