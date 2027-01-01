//! Who is visiting the public copy, and how much each of them may do.
//!
//! A visitor is an internet address. People who share one, such as at work, share its limits too. Someone with many
//! unrelated addresses can still take every place: these limits only make that hard work.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::limiter::Limiter;

/// Open at the same time, for everyone together.
const MOST_PAGES: usize = 100;
/// For one visitor.
const MOST_PAGES_EACH: usize = 5;
/// An owner of many IPv6 networks gets this many times what one visitor gets, for all of them together.
const OWNER_SHARE: u32 = 4;

/// For everyone together, so that a flood cannot use up a day's accounts in seconds.
const ALL_NEW_ACCOUNTS: Rate = Rate(30, Duration::from_secs(5));
// For one visitor.
const MESSAGES: Rate = Rate(30, Duration::from_millis(100));
/// A full one is 80 KB, and comes from a home's upload.
const CHARTS: Rate = Rate(10, Duration::from_secs(2));
const NEW_ACCOUNTS: Rate = Rate(5, Duration::from_secs(12 * 60));
/// Each new page is sent everything so far.
const CONNECTIONS: Rate = Rate(20, Duration::from_secs(3));
/// Opening the page takes six.
const FILES: Rate = Rate(60, Duration::from_secs(1));

const CLEAN_EVERY: Duration = Duration::from_secs(60);

/// How many may be saved up, and how often one more is added.
#[derive(Clone, Copy)]
struct Rate(u32, Duration);

impl Rate {
    fn times(self, share: u32) -> Self {
        Self(self.0 * share, self.1 / share)
    }

    fn limiter(self, now: Instant) -> Limiter {
        Limiter::new(self.0, self.1, now)
    }
}

/// Everyone who is here or was not long ago. Clones share the same counts.
#[derive(Clone)]
pub struct Visitors(Arc<Mutex<Counts>>);

struct Counts {
    networks: HashMap<Network, Usage>,
    new_accounts: Limiter,
    cleaned: Instant,
}

/// Either one visitor or an owner of many networks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Network {
    address: IpAddr,
    is_owner: bool,
}

struct Usage {
    pages: usize,
    most_pages: usize,
    messages: Limiter,
    charts: Limiter,
    new_accounts: Limiter,
    connections: Limiter,
    files: Limiter,
}

/// One open page. Dropping it gives the place back, however the connection ended. C#: `IDisposable`, but nobody can
/// forget to call it.
pub struct Place {
    visitors: Visitors,
    address: IpAddr,
}

impl Default for Visitors {
    fn default() -> Self {
        Self::new()
    }
}

impl Visitors {
    pub fn new() -> Self {
        let now = Instant::now();
        Self(Arc::new(Mutex::new(Counts {
            networks: HashMap::new(),
            new_accounts: ALL_NEW_ACCOUNTS.limiter(now),
            cleaned: now,
        })))
    }

    /// `None` if the market or this visitor has no place left, or if they open pages too quickly.
    pub fn enter(&self, address: IpAddr, now: Instant) -> Option<Place> {
        let mut counts = self.lock();
        if !counts.allow(address, now, |usage| &mut usage.connections) {
            return None;
        }
        // Owners count the same pages again.
        let visitors = counts.networks.iter().filter(|(key, _)| !key.is_owner);
        let open: usize = visitors.map(|(_, usage)| usage.pages).sum();
        let mut own = networks(address);
        if open >= MOST_PAGES
            || own.any(|key| counts.networks[&key].pages >= counts.networks[&key].most_pages)
        {
            return None;
        }
        counts.change_pages(address, |pages| pages + 1);
        Some(Place {
            visitors: self.clone(),
            address,
        })
    }

    /// Whether this visitor may have one more of the page's files.
    pub fn may_load(&self, address: IpAddr, now: Instant) -> bool {
        self.lock().allow(address, now, |usage| &mut usage.files)
    }

    /// How many visitors it has in memory.
    pub fn remembered(&self) -> usize {
        self.lock().networks.len()
    }

    fn lock(&self) -> MutexGuard<'_, Counts> {
        self.0.lock().expect("nothing panics while holding this")
    }
}

impl Counts {
    /// Uses up one of something, if the visitor and the owner of their network both have one.
    fn allow(
        &mut self,
        address: IpAddr,
        now: Instant,
        limiter: impl Fn(&mut Usage) -> &mut Limiter,
    ) -> bool {
        self.clean(now);
        networks(address).all(|key| {
            let usage = self.networks.entry(key);
            limiter(usage.or_insert_with(|| Usage::new(key.is_owner, now))).allow(now)
        })
    }

    fn change_pages(&mut self, address: IpAddr, change: impl Fn(usize) -> usize) {
        for key in networks(address) {
            let usage = self.networks.get_mut(&key);
            let usage = usage.expect("a visitor with a page open is never forgotten");
            usage.pages = change(usage.pages);
        }
    }

    /// Forgets those with nothing open and nothing used up, who are the same as someone new.
    fn clean(&mut self, now: Instant) {
        if now.saturating_duration_since(self.cleaned) < CLEAN_EVERY {
            return;
        }
        self.cleaned = now;
        self.networks
            .retain(|_, usage| usage.pages > 0 || !usage.is_unused(now));
    }
}

impl Usage {
    fn new(is_owner: bool, now: Instant) -> Self {
        let share = if is_owner { OWNER_SHARE } else { 1 };
        let limiter = |rate: Rate| rate.times(share).limiter(now);
        Self {
            pages: 0,
            most_pages: MOST_PAGES_EACH * share as usize,
            messages: limiter(MESSAGES),
            charts: limiter(CHARTS),
            new_accounts: limiter(NEW_ACCOUNTS),
            connections: limiter(CONNECTIONS),
            files: limiter(FILES),
        }
    }

    fn is_unused(&mut self, now: Instant) -> bool {
        [
            &mut self.messages,
            &mut self.charts,
            &mut self.new_accounts,
            &mut self.connections,
            &mut self.files,
        ]
        .into_iter()
        .all(|limiter| limiter.is_full(now))
    }
}

impl Place {
    /// Uses up one message, if there is one.
    pub fn may_send(&self, now: Instant) -> bool {
        let mut counts = self.visitors.lock();
        counts.allow(self.address, now, |usage| &mut usage.messages)
    }

    /// Uses up one chart, if there is one.
    pub fn may_have_chart(&self, now: Instant) -> bool {
        let mut counts = self.visitors.lock();
        counts.allow(self.address, now, |usage| &mut usage.charts)
    }

    /// Uses up one new account, or says why not.
    pub fn may_join(&self, now: Instant) -> Result<(), &'static str> {
        let mut counts = self.visitors.lock();
        if !counts.allow(self.address, now, |usage| &mut usage.new_accounts) {
            return Err("Too many new accounts from your connection. Try again later.");
        }
        // Last, so that someone refused above does not use up everyone's.
        if !counts.new_accounts.allow(now) {
            return Err("Many people are joining right now. Try again in a minute.");
        }
        Ok(())
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut counts = self.visitors.lock();
        counts.change_pages(self.address, |pages| pages - 1);
    }
}

/// Who an address counts for. A home gets a whole /64 of IPv6, the first half of the address, and can use any address in
/// it. Its owner may have a /48, which is 65,536 of those.
fn networks(address: IpAddr) -> impl Iterator<Item = Network> {
    let first = |six: Ipv6Addr, bits: u32| {
        IpAddr::from(Ipv6Addr::from_bits(
            six.to_bits() & (u128::MAX << (128 - bits)),
        ))
    };
    let (visitor, owner) = match address.to_canonical() {
        IpAddr::V6(six) => (first(six, 64), Some(first(six, 48))),
        four => (four, None),
    };
    let visitor = Network {
        address: visitor,
        is_owner: false,
    };
    let owner = owner.map(|address| Network {
        address,
        is_owner: true,
    });
    std::iter::once(visitor).chain(owner)
}
