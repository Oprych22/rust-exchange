//! The cash and shares rules as the market had them before change 12, when an account kept a balance for every stock.
//! Kept only for the simple market. A trait, because Rust does not let a test add plain methods to another crate's type.

use exchange::accounts::Account;
use exchange::types::{Price, Quantity, Refusal, Side, StockId};

pub trait AccountRules {
    fn hold(
        &mut self,
        stock: StockId,
        side: Side,
        price: Price,
        quantity: Quantity,
    ) -> Result<(), Refusal>;
    fn release(&mut self, stock: StockId, side: Side, price: Price, quantity: Quantity);
    fn bought(&mut self, stock: StockId, limit: Price, paid: Price, quantity: Quantity);
    fn sold(&mut self, stock: StockId, paid: Price, quantity: Quantity);
}

impl AccountRules for Account {
    /// Sets aside what a new order needs: cash for a buy, shares for a sell.
    /// The market has already checked that the stock exists; that goes for the methods below too.
    fn hold(
        &mut self,
        stock: StockId,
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
                self.free_cash = self
                    .free_cash
                    .checked_sub(cost)
                    .ok_or(Refusal::NotEnoughCash)?;
                self.held_cash += cost;
            }
            Side::Sell => {
                let own = &mut self.shares[stock.0];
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
    fn release(&mut self, stock: StockId, side: Side, price: Price, quantity: Quantity) {
        match side {
            Side::Buy => {
                let cash = value(price, quantity);
                self.held_cash -= cash;
                self.free_cash += cash;
            }
            Side::Sell => {
                let shares = u64::from(quantity.0);
                let own = &mut self.shares[stock.0];
                own.held -= shares;
                own.free += shares;
            }
        }
    }

    /// `limit` is what the order set aside per share and `paid` is the traded price. The difference comes back.
    fn bought(&mut self, stock: StockId, limit: Price, paid: Price, quantity: Quantity) {
        let set_aside = value(limit, quantity);
        self.held_cash -= set_aside;
        self.free_cash += set_aside - value(paid, quantity);
        self.shares[stock.0].free += u64::from(quantity.0);
    }

    fn sold(&mut self, stock: StockId, paid: Price, quantity: Quantity) {
        self.shares[stock.0].held -= u64::from(quantity.0);
        self.free_cash += value(paid, quantity);
    }
}

/// Cannot overflow for an order that passed `hold`, because it is never more than the amount checked there.
fn value(price: Price, quantity: Quantity) -> u64 {
    price.0 * u64::from(quantity.0)
}
