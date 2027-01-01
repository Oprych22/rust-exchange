//! Public demo, task 5: who may open a page, and how much each visitor may do.
//! Run with `cargo test -p market-server --test visitors`.

use std::net::IpAddr;
use std::time::{Duration, Instant};

use market_server::visitors::{Place, Visitors};

fn address(text: &str) -> IpAddr {
    text.parse().unwrap()
}

/// A different visitor for each number.
fn visitor(number: usize) -> IpAddr {
    IpAddr::from([10, 0, (number / 250) as u8, (number % 250) as u8])
}

fn enter(visitors: &Visitors, from: &str, now: Instant) -> Option<Place> {
    visitors.enter(address(from), now)
}

#[test]
fn a_visitor_has_five_pages() {
    let (visitors, now) = (Visitors::new(), Instant::now());
    let mut pages: Vec<_> = (0..5)
        .map(|_| enter(&visitors, "192.0.2.1", now).expect("one of the first five"))
        .collect();
    assert!(enter(&visitors, "192.0.2.1", now).is_none());
    assert!(enter(&visitors, "192.0.2.2", now).is_some(), "someone else");

    pages.pop();
    assert!(
        enter(&visitors, "192.0.2.1", now).is_some(),
        "one was closed"
    );
}

#[test]
fn the_market_has_a_hundred_pages() {
    let (visitors, now) = (Visitors::new(), Instant::now());
    let mut pages: Vec<_> = (0..100)
        .map(|number| visitors.enter(visitor(number), now).expect("there is room"))
        .collect();
    assert!(visitors.enter(visitor(100), now).is_none());
    pages.pop();
    assert!(visitors.enter(visitor(100), now).is_some());
}

/// A home or a phone gets a whole /64, so one person could use any address in it.
#[test]
fn one_ipv6_network_is_one_visitor() {
    let (visitors, now) = (Visitors::new(), Instant::now());
    let _pages: Vec<_> = (1..=5)
        .map(|end| enter(&visitors, &format!("2001:db8:0:1:{end}::{end}"), now).unwrap())
        .collect();
    assert!(enter(&visitors, "2001:db8:0:1::99", now).is_none());
    assert!(enter(&visitors, "2001:db8:0:2::99", now).is_some());
}

#[test]
fn an_ipv4_address_written_as_ipv6_is_the_same_visitor() {
    let (visitors, now) = (Visitors::new(), Instant::now());
    let _pages = [(); 5].map(|()| enter(&visitors, "192.0.2.1", now).unwrap());
    assert!(enter(&visitors, "::ffff:192.0.2.1", now).is_none());
    assert!(enter(&visitors, "::ffff:192.0.2.2", now).is_some());
}

#[test]
fn pages_of_one_visitor_share_their_limits() {
    let (visitors, now) = (Visitors::new(), Instant::now());
    let one = enter(&visitors, "192.0.2.1", now).unwrap();
    let two = enter(&visitors, "192.0.2.1", now).unwrap();
    let other = enter(&visitors, "192.0.2.2", now).unwrap();
    for turn in 0..30 {
        assert!([&one, &two][turn % 2].may_send(now));
    }
    assert!(!one.may_send(now) && !two.may_send(now));
    assert!(other.may_send(now));
    assert!(one.may_send(now + Duration::from_millis(100)));

    for turn in 0..5 {
        assert!([&one, &two][turn % 2].may_join(now).is_ok());
    }
    assert!(one.may_join(now).is_err() && two.may_join(now).is_err());
    assert!(other.may_join(now).is_ok());
    let minutes = |count: u64| now + Duration::from_secs(60 * count);
    assert!(!one.may_join(minutes(11)).is_ok());
    assert!(one.may_join(minutes(12)).is_ok());
}

#[test]
fn coming_back_does_not_start_again() {
    let (visitors, now) = (Visitors::new(), Instant::now());
    let page = enter(&visitors, "192.0.2.1", now).unwrap();
    while page.may_send(now) {}
    while page.may_join(now).is_ok() {}
    drop(page);
    let page = enter(&visitors, "192.0.2.1", now).unwrap();
    assert!(!page.may_send(now) && page.may_join(now).is_err());
}

#[test]
fn forgets_visitors_who_have_gone() {
    let (visitors, now) = (Visitors::new(), Instant::now());
    let page = enter(&visitors, "192.0.2.1", now).unwrap();
    page.may_join(now).unwrap();
    drop(page);
    let _other = enter(&visitors, "192.0.2.2", now).unwrap();
    assert_eq!(visitors.remembered(), 2, "the first has used something up");
    let later = now + Duration::from_secs(12 * 60);
    let _another = enter(&visitors, "192.0.2.3", later).unwrap();
    assert_eq!(
        visitors.remembered(),
        2,
        "the first has gone, the second is still here"
    );
}

/// Anyone can get 65,536 IPv6 networks for nothing, next to each other.
#[test]
fn many_networks_of_one_owner_have_a_limit_together() {
    let (visitors, now) = (Visitors::new(), Instant::now());
    let from = |block: u32, number: u32| format!("2001:db8:{block:x}:{number:x}::1");
    let pages: Vec<_> = (0..100)
        .filter_map(|number| enter(&visitors, &from(1, number), now))
        .collect();
    assert_eq!(pages.len(), 20);
    let joined = pages.iter().cycle().take(100);
    assert_eq!(joined.filter(|page| page.may_join(now).is_ok()).count(), 20);

    let other = enter(&visitors, &from(2, 0), now).expect("there is room for others");
    assert!(other.may_send(now) && other.may_join(now).is_ok());
}

#[test]
fn new_accounts_have_a_limit_for_everyone_together() {
    let (visitors, now) = (Visitors::new(), Instant::now());
    let pages: Vec<_> = (0..50)
        .map(|number| visitors.enter(visitor(number), now).unwrap())
        .collect();
    let joined = pages.iter().filter(|page| page.may_join(now).is_ok());
    assert_eq!(joined.count(), 30);
    let later = now + Duration::from_secs(5);
    assert!(pages[49].may_join(later).is_ok());
    assert!(pages[48].may_join(later).is_err());
}

#[test]
fn charts_are_limited_because_they_are_large() {
    let (visitors, now) = (Visitors::new(), Instant::now());
    let page = enter(&visitors, "192.0.2.1", now).unwrap();
    let charts = (0..20).filter(|_| page.may_have_chart(now));
    assert_eq!(charts.count(), 10);
    assert!(page.may_have_chart(now + Duration::from_secs(2)));
}

#[test]
fn opening_and_closing_all_the_time_is_limited() {
    let (visitors, now) = (Visitors::new(), Instant::now());
    let opened = (0..50).filter(|_| enter(&visitors, "192.0.2.1", now).is_some());
    assert_eq!(opened.count(), 20);
    assert!(enter(&visitors, "192.0.2.1", now + Duration::from_secs(3)).is_some());
}

#[test]
fn files_are_limited() {
    let (visitors, now) = (Visitors::new(), Instant::now());
    let loads = (0..100).filter(|_| visitors.may_load(address("192.0.2.1"), now));
    assert_eq!(loads.count(), 60);
    assert!(visitors.may_load(address("192.0.2.2"), now));
    assert!(visitors.may_load(address("192.0.2.1"), now + Duration::from_secs(1)));
}
