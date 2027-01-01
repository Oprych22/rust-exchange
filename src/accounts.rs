//! One trader's cash and shares.
//!
//! What someone owns is free + held. Held is what their waiting orders have set aside, so it cannot be used twice.

use crate::types::{Price, Quantity, Refusal, Side};

/// How many shares of one stock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shares {
    pub free: u64,
    pub held: u64,
}

impl Shares {
    /// None of them held.
    pub fn new(free: u64) -> Self {
        Self { free, held: 0 }
    }
}

/// One pot of cash for every stock. Its methods also get the trader's shares of the one stock that the order is in, so
/// whoever calls them decides how to keep the shares.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cash {
    pub free: u64,
    pub held: u64,
}

/// Everything someone owns, written out in full for them to see.
#[derive(Debug, Clone, PartialEq)]
pub struct Account {
    pub free_cash: u64,
    pub held_cash: u64,
    /// The place in the list is the `StockId`.
    pub shares: Vec<Shares>,
}

impl Account {
    /// `shares` of each stock.
    pub fn new(cash: u64, shares: u64, stocks: usize) -> Self {
        Self {
            free_cash: cash,
            held_cash: 0,
            shares: vec![Shares::new(shares); stocks],
        }
    }
}

impl Cash {
    /// None of it held.
    pub fn new(free: u64) -> Self {
        Self { free, held: 0 }
    }

    /// Sets aside what a new order needs: cash for a buy, shares for a sell. Changes nothing if it refuses.
    pub fn hold(
        &mut self,
        own: &mut Shares,
        side: Side,
        price: Price,
        quantity: Quantity,
    ) -> Result<(), Refusal> {
        // Checked for sells too: the buyer who meets this order must be able to work out the cost.
        let cost = price
            .0
            .checked_mul(u64::from(quantity.0))
            .ok_or(Refusal::TooLarge)?;
        let shares = u64::from(quantity.0);

        match side {
            Side::Buy => {
                // `checked_sub` is `None` when the answer would be below zero.
                self.free = self.free.checked_sub(cost).ok_or(Refusal::NotEnoughCash)?;
                self.held += cost;
            }
            Side::Sell => {
                own.free = own
                    .free
                    .checked_sub(shares)
                    .ok_or(Refusal::NotEnoughShares)?;
                own.held += shares;
            }
        }
        Ok(())
    }

    /// Gives back what a cancelled order still had set aside.
    pub fn release(&mut self, own: &mut Shares, side: Side, price: Price, quantity: Quantity) {
        match side {
            Side::Buy => {
                let cash = value(price, quantity);
                self.held -= cash;
                self.free += cash;
            }
            Side::Sell => {
                let shares = u64::from(quantity.0);
                own.held -= shares;
                own.free += shares;
            }
        }
    }

    /// `limit` is what the order set aside per share and `paid` is the traded price. The difference comes back.
    pub fn bought(&mut self, own: &mut Shares, limit: Price, paid: Price, quantity: Quantity) {
        let set_aside = value(limit, quantity);
        self.held -= set_aside;
        self.free += set_aside - value(paid, quantity);
        own.free += u64::from(quantity.0);
    }

    pub fn sold(&mut self, own: &mut Shares, paid: Price, quantity: Quantity) {
        own.held -= u64::from(quantity.0);
        self.free += value(paid, quantity);
    }
}

/// Cannot overflow for an order that passed `hold`, because it is never more than the amount checked there.
fn value(price: Price, quantity: Quantity) -> u64 {
    price.0 * u64::from(quantity.0)
}
