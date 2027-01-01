//! The market: who is trading, what they own, which orders are theirs, and an order book for each stock.
//!
//! A book knows nothing about people. This checks a request, runs it on the stock's book, then settles every trade the book
//! reports. It knows nothing about the web, threads or the time.

use std::collections::HashSet;

use crate::accounts::{Account, Cash, Shares};
use crate::book::OrderBook;
use crate::ids::Ids;
use crate::types::{Command, Event, OrderId, Price, Quantity, Refusal, Side, StockId, TraderId};

pub const STARTING_CASH: u64 = 1_000_000;
/// Of each stock.
pub const STARTING_SHARES: u64 = 20;
const MOST_PEOPLE: usize = 1_000;
/// Waiting in one stock, for one trader.
const MOST_ORDERS: usize = 50;
const NAME_LENGTH: std::ops::RangeInclusive<usize> = 2..=20;

#[derive(Debug, Clone, PartialEq)]
pub struct Trade {
    /// Counts up across all stocks.
    pub number: u64,
    pub stock: StockId,
    pub price: Price,
    pub quantity: Quantity,
    pub buyer: TraderId,
    pub seller: TraderId,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub order: OrderId,
    pub trades: Vec<Trade>,
}

/// An order that is waiting in the book.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenOrder {
    pub id: OrderId,
    pub stock: StockId,
    pub side: Side,
    pub price: Price,
    pub left: Quantity,
}

/// Everything one trader may see about themselves. `orders` has the oldest first.
#[derive(Debug, Clone, PartialEq)]
pub struct TraderView {
    pub name: String,
    pub account: Account,
    pub orders: Vec<OpenOrder>,
}

struct Trader {
    name: String,
    cash: Cash,
    /// Of each stock. Still what they have of every stock that is not in `holdings`.
    starting_shares: u64,
    /// The stocks they have used, in order of stock.
    holdings: Vec<HoldingPlace>,
}

struct HoldingPlace {
    stock: u32,
    /// In the market's `holdings`.
    place: u32,
}

/// What one trader has in one stock. It is made for their first accepted order there, so a trader takes memory only for
/// the stocks they use. An order from someone else can only ever meet one of theirs, so it never needs a new one.
struct Holding {
    /// The trader's place in `traders`.
    trader: u32,
    stock: u32,
    shares: Shares,
    /// Waiting orders, oldest first. New ids are always higher, so they are in order of id too.
    orders: Vec<OwnOrder>,
}

struct OwnOrder {
    id: OrderId,
    price: Price,
    left: Quantity,
    side: Side,
}

impl Holding {
    /// Panics if the order is not here.
    fn position(&self, id: OrderId) -> usize {
        self.orders
            .binary_search_by_key(&id.0, |own| own.id.0)
            .expect("the order is in its owner's list")
    }
}

#[derive(Default)]
struct Stock {
    book: OrderBook,
    last_price: Option<Price>,
}

pub struct Market {
    /// The place in the list is the `StockId`.
    stocks: Vec<Stock>,
    /// Trader 1 is first. Nobody ever leaves, so a trader's place never changes: see `place_of`.
    traders: Vec<Trader>,
    /// In the order they were first used. Nothing is ever taken out, so a holding's place never changes.
    holdings: Vec<Holding>,
    /// Lower-case names, to spot one already in use.
    names: HashSet<String>,
    /// Which of `holdings` each waiting order is in, which also says whose it is.
    owners: Ids,
    people: usize,
    last_order: u64,
    last_trade: u64,
    /// Reused for every request, so the books do not need new memory each time.
    events: Vec<Event>,
}

impl Market {
    /// A market in this many stocks, all with empty books.
    pub fn new(stocks: usize) -> Self {
        Self {
            stocks: std::iter::repeat_with(Stock::default)
                .take(stocks)
                .collect(),
            traders: Vec::new(),
            holdings: Vec::new(),
            names: HashSet::new(),
            owners: Ids::new(),
            people: 0,
            last_order: 0,
            last_trade: 0,
            events: Vec::new(),
        }
    }

    pub fn stock_count(&self) -> usize {
        self.stocks.len()
    }

    /// Adds a person, with the same start as everyone else.
    pub fn join(&mut self, name: &str) -> Result<TraderId, Refusal> {
        if self.people == MOST_PEOPLE {
            return Err(Refusal::MarketFull);
        }
        let trader = self.add_trader(name, STARTING_CASH, STARTING_SHARES)?;
        self.people += 1;
        Ok(trader)
    }

    /// Adds a trader with any start, `shares` being of each stock, not counted as a person: the market maker, bots,
    /// tests and timing.
    pub fn add_trader(&mut self, name: &str, cash: u64, shares: u64) -> Result<TraderId, Refusal> {
        let name = name.trim();
        if !NAME_LENGTH.contains(&name.chars().count()) || name.chars().any(char::is_control) {
            return Err(Refusal::BadName);
        }
        // `insert` returns false if it was already there.
        if !self.names.insert(name.to_lowercase()) {
            return Err(Refusal::NameTaken);
        }

        self.traders.push(Trader {
            name: name.to_string(),
            cash: Cash::new(cash),
            starting_shares: shares,
            holdings: Vec::new(),
        });
        Ok(TraderId(self.traders.len() as u64))
    }

    pub fn place(
        &mut self,
        trader: TraderId,
        stock: StockId,
        side: Side,
        price: Price,
        quantity: Quantity,
    ) -> Result<Placed, Refusal> {
        let taker = self
            .traders
            .get_mut(place_of(trader))
            .ok_or(Refusal::UnknownTrader)?;
        // `get_mut` is `None` for a number past the end, where `[]` would panic.
        let book = &mut self
            .stocks
            .get_mut(stock.0)
            .ok_or(Refusal::UnknownStock)?
            .book;
        if price.0 == 0 {
            return Err(Refusal::ZeroPrice);
        }
        if quantity.0 == 0 {
            return Err(Refusal::ZeroQuantity);
        }
        // `Ok` has the holding's place, and `Err` where a new one goes to keep the trader's list in order.
        let found = taker
            .holdings
            .binary_search_by_key(&stock.0, |own| own.stock as usize)
            .map(|position| taker.holdings[position].place);
        // Not kept unless the order is accepted, or orders that are refused could use up the memory.
        let mut first = None;
        let own = match found {
            Ok(place) => &mut self.holdings[place as usize],
            Err(_) => first.insert(Holding {
                trader: small(place_of(trader)),
                stock: small(stock.0),
                shares: Shares::new(taker.starting_shares),
                orders: Vec::new(),
            }),
        };
        if own.orders.len() >= MOST_ORDERS {
            return Err(Refusal::TooManyOrders);
        }
        // Only an order that would trade at all can meet one of the trader's own, and most would not.
        let best = match side {
            Side::Buy => book.best_ask(),
            Side::Sell => book.best_bid(),
        };
        if best.is_some_and(|best| prices_meet(side, price, best))
            && let Some(own) = own
                .orders
                .iter()
                .find(|own| own.side != side && prices_meet(side, price, own.price))
        {
            return Err(Refusal::WouldTradeWithYourself { order: own.id });
        }
        // The last check, because it is the one that changes something.
        taker.cash.hold(&mut own.shares, side, price, quantity)?;

        self.last_order += 1;
        let id = OrderId(self.last_order);
        // Record the whole order as waiting. Settling the trades below then treats both sides the same way.
        own.orders.push(OwnOrder {
            id,
            price,
            left: quantity,
            side,
        });
        let place = found.unwrap_or_else(|position| {
            let place = small(self.holdings.len());
            let stock = small(stock.0);
            taker
                .holdings
                .insert(position, HoldingPlace { stock, place });
            self.holdings.extend(first);
            place
        });
        self.owners.insert(id, place);

        // Take the list out while using it: `settle` needs all of `self`, which could not be lent while the loop
        // was still reading `self.events`.
        let mut events = std::mem::take(&mut self.events);
        events.clear();
        book.execute(
            Command::Limit {
                id,
                side,
                price,
                quantity,
            },
            &mut events,
        );

        let mut trades = Vec::new();
        for event in &events {
            match event {
                Event::Accepted { .. } => {}
                Event::Traded {
                    maker,
                    price,
                    quantity,
                    ..
                } => trades.push(self.settle(stock, side, id, *maker, *price, *quantity)),
                Event::Cancelled { .. } | Event::Rejected { .. } => {
                    unreachable!("the book refused an order the market had checked: {event:?}")
                }
            }
        }
        self.events = events;

        Ok(Placed { order: id, trades })
    }

    /// Returns the quantity that was still waiting.
    pub fn cancel(&mut self, trader: TraderId, order: OrderId) -> Result<Quantity, Refusal> {
        let owner = self
            .traders
            .get_mut(place_of(trader))
            .ok_or(Refusal::UnknownTrader)?;
        let place = self.owners.get(order).ok_or(Refusal::NotYourOrder)?;
        let holding = &mut self.holdings[place as usize];
        if holding.trader as usize != place_of(trader) {
            return Err(Refusal::NotYourOrder);
        }

        let position = holding.position(order);
        let own = holding.orders.remove(position);
        owner
            .cash
            .release(&mut holding.shares, own.side, own.price, own.left);
        self.owners.remove(order);

        self.events.clear();
        self.stocks[holding.stock as usize]
            .book
            .execute(Command::Cancel { id: order }, &mut self.events);
        debug_assert_eq!(
            self.events,
            [Event::Cancelled {
                id: order,
                quantity: own.left
            }]
        );
        Ok(own.left)
    }

    pub fn view(&self, trader: TraderId) -> Option<TraderView> {
        let trader = self.traders.get(place_of(trader))?;

        let mut account = Account::new(trader.cash.free, trader.starting_shares, self.stocks.len());
        account.held_cash = trader.cash.held;
        let mut orders = Vec::new();
        for own in &trader.holdings {
            let holding = &self.holdings[own.place as usize];
            let stock = StockId(own.stock as usize);
            account.shares[stock.0] = holding.shares;
            orders.extend(holding.orders.iter().map(|own| OpenOrder {
                id: own.id,
                stock,
                side: own.side,
                price: own.price,
                left: own.left,
            }));
        }
        orders.sort_unstable_by_key(|order| order.id.0);

        Some(TraderView {
            name: trader.name.clone(),
            account,
            orders,
        })
    }

    /// Panics if there is no such stock, as `last_price` does.
    pub fn best_prices(&self, stock: StockId, side: Side, count: usize) -> Vec<(Price, u64)> {
        self.stocks[stock.0].book.best_prices(side, count)
    }

    /// `None` until the stock's first trade.
    pub fn last_price(&self, stock: StockId) -> Option<Price> {
        self.stocks[stock.0].last_price
    }

    /// Moves the cash and shares for one trade. `side` is the taker's.
    fn settle(
        &mut self,
        stock: StockId,
        side: Side,
        taker: OrderId,
        maker: OrderId,
        price: Price,
        quantity: Quantity,
    ) -> Trade {
        let (buy, sell) = match side {
            Side::Buy => (taker, maker),
            Side::Sell => (maker, taker),
        };
        // One after the other: Rust will not lend out two traders from the same list at once.
        let buyer = self.fill(buy, price, quantity);
        let seller = self.fill(sell, price, quantity);

        self.last_trade += 1;
        self.stocks[stock.0].last_price = Some(price);
        Trade {
            number: self.last_trade,
            stock,
            price,
            quantity,
            buyer,
            seller,
        }
    }

    /// Updates one side of a trade, and forgets the order once nothing is left of it. Returns its owner.
    fn fill(&mut self, order: OrderId, paid: Price, quantity: Quantity) -> TraderId {
        let place = self
            .owners
            .get(order)
            .expect("every waiting order has an owner");
        let holding = &mut self.holdings[place as usize];
        let cash = &mut self.traders[holding.trader as usize].cash;
        let position = holding.position(order);

        let own = &mut holding.orders[position];
        own.left.0 -= quantity.0;
        match own.side {
            Side::Buy => cash.bought(&mut holding.shares, own.price, paid, quantity),
            Side::Sell => cash.sold(&mut holding.shares, paid, quantity),
        }
        if own.left.0 == 0 {
            holding.orders.remove(position);
            self.owners.remove(order);
        }
        TraderId(u64::from(holding.trader) + 1)
    }
}

/// A place in a list, in half the memory. Panics past 4 billion, when the machine would have run out of memory anyway.
fn small(place: usize) -> u32 {
    u32::try_from(place).expect("fewer than 4 billion")
}

/// Where a trader is in the list. For 0, which nobody has, it is a place far past the end.
fn place_of(trader: TraderId) -> usize {
    trader.0.wrapping_sub(1) as usize
}

/// Whether a new order at `price` could trade with one waiting on the other side at `waiting`.
fn prices_meet(side: Side, price: Price, waiting: Price) -> bool {
    match side {
        Side::Buy => waiting <= price,
        Side::Sell => waiting >= price,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the memory depends on: a holding for each stock someone has used, not for each stock there is.
    #[test]
    fn only_used_stocks_take_memory() {
        let mut market = Market::new(5_000);
        let ann = market.add_trader("Ann", 1_000, 10).unwrap();
        let bob = market.add_trader("Bob", 1_000, 10).unwrap();
        assert_eq!(market.holdings.len(), 0);

        let mut place = |trader, stock, side, quantity| {
            market
                .place(trader, StockId(stock), side, Price(100), Quantity(quantity))
                .map(|placed| (placed.order, placed.trades.len()))
        };
        for stock in 0..5_000 {
            let refused = place(ann, stock, Side::Buy, 11);
            assert_eq!(refused, Err(Refusal::NotEnoughCash));
        }
        // Not in order of stock, so the second goes in front of the first.
        let (order, _) = place(ann, 4_999, Side::Buy, 2).unwrap();
        place(ann, 7, Side::Buy, 1).unwrap();
        assert_eq!(place(bob, 7, Side::Sell, 1).unwrap().1, 1);
        place(ann, 7, Side::Buy, 1).unwrap();
        market.cancel(ann, order).unwrap();
        assert_eq!(market.holdings.len(), 3);

        let shares = market.view(ann).unwrap().account.shares;
        assert_eq!((shares[7].free, shares[8].free), (11, 10));
        assert_eq!((shares[4_999].free, shares.len()), (10, 5_000));
    }
}
