//! The market as it was before its speed work, kept only to check the fast one against. Do not make it faster.
//! It shares the book and the types with the fast one: only what the market itself does is compared.

mod accounts;

use std::collections::{HashMap, HashSet};

use accounts::AccountRules;
use exchange::accounts::Account;
use exchange::book::OrderBook;
use exchange::market::{OpenOrder, Placed, STARTING_CASH, STARTING_SHARES, Trade, TraderView};
use exchange::types::{Command, Event, OrderId, Price, Quantity, Refusal, Side, StockId, TraderId};

const MOST_PEOPLE: usize = 1_000;
const MOST_ORDERS: usize = 50;
const NAME_LENGTH: std::ops::RangeInclusive<usize> = 2..=20;

#[derive(Default)]
struct Stock {
    book: OrderBook,
    last_price: Option<Price>,
}

pub struct SimpleMarket {
    /// The place in the list is the `StockId`.
    stocks: Vec<Stock>,
    traders: HashMap<TraderId, TraderView>,
    /// Lower-case names, to spot one already in use.
    names: HashSet<String>,
    /// Who placed each waiting order.
    owners: HashMap<OrderId, TraderId>,
    people: usize,
    last_order: u64,
    last_trade: u64,
    /// Reused for every request, so the books do not need new memory each time.
    events: Vec<Event>,
}

impl SimpleMarket {
    /// A market in this many stocks, all with empty books.
    pub fn new(stocks: usize) -> Self {
        Self {
            stocks: std::iter::repeat_with(Stock::default)
                .take(stocks)
                .collect(),
            traders: HashMap::new(),
            names: HashSet::new(),
            owners: HashMap::new(),
            people: 0,
            last_order: 0,
            last_trade: 0,
            events: Vec::new(),
        }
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

        let id = TraderId(self.traders.len() as u64 + 1);
        self.traders.insert(
            id,
            TraderView {
                name: name.to_string(),
                account: Account::new(cash, shares, self.stocks.len()),
                orders: Vec::new(),
            },
        );
        Ok(id)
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
            .get_mut(&trader)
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
        let in_stock = || taker.orders.iter().filter(|own| own.stock == stock);
        if in_stock().count() >= MOST_ORDERS {
            return Err(Refusal::TooManyOrders);
        }
        if let Some(own) =
            in_stock().find(|own| own.side != side && prices_meet(side, price, own.price))
        {
            return Err(Refusal::WouldTradeWithYourself { order: own.id });
        }
        // The last check, because it is the one that changes something.
        taker.account.hold(stock, side, price, quantity)?;

        self.last_order += 1;
        let id = OrderId(self.last_order);
        // Record the whole order as waiting. Settling the trades below then treats both sides the same way.
        taker.orders.push(OpenOrder {
            id,
            stock,
            side,
            price,
            left: quantity,
        });
        self.owners.insert(id, trader);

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
            .get_mut(&trader)
            .ok_or(Refusal::UnknownTrader)?;
        let position = owner
            .orders
            .iter()
            .position(|own| own.id == order)
            .ok_or(Refusal::NotYourOrder)?;

        let own = owner.orders.remove(position);
        owner
            .account
            .release(own.stock, own.side, own.price, own.left);
        self.owners.remove(&order);

        self.events.clear();
        self.stocks[own.stock.0]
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
        self.traders.get(&trader).cloned()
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
        // One after the other: Rust will not lend out two traders from the same map at once.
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
        let owner = self.owners[&order];
        let trader = self
            .traders
            .get_mut(&owner)
            .expect("every order's owner is a trader");
        let position = trader
            .orders
            .iter()
            .position(|own| own.id == order)
            .expect("a traded order is in its owner's list");

        let own = &mut trader.orders[position];
        own.left.0 -= quantity.0;
        match own.side {
            Side::Buy => trader.account.bought(own.stock, own.price, paid, quantity),
            Side::Sell => trader.account.sold(own.stock, paid, quantity),
        }
        if own.left.0 == 0 {
            trader.orders.remove(position);
            self.owners.remove(&order);
        }
        owner
    }
}

/// Whether a new order at `price` could trade with one waiting on the other side at `waiting`.
fn prices_meet(side: Side, price: Price, waiting: Price) -> bool {
    match side {
        Side::Buy => waiting <= price,
        Side::Sell => waiting >= price,
    }
}
