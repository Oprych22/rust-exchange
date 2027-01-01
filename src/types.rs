//! The words the exchange speaks: ids, prices, commands and events.

#[derive(Debug, PartialEq, PartialOrd, Copy, Clone, Eq, Ord)]
pub struct Price(pub u64);

#[derive(Debug, PartialEq, PartialOrd, Copy, Clone)]
pub struct Quantity(pub u32);

#[derive(Debug, PartialEq, Eq, Hash, Copy, Clone)]
pub struct OrderId(pub u64);

#[derive(Debug, PartialEq, Copy, Clone)]
pub enum Side {
    Buy,
    Sell,
}

#[derive(Debug, PartialEq)]
pub enum Event {
    Accepted {
        id: OrderId,
    },
    Traded {
        taker: OrderId,
        maker: OrderId,
        price: Price,
        quantity: Quantity,
    },
    Cancelled {
        id: OrderId,
        quantity: Quantity,
    }, // what was left
    Rejected {
        id: OrderId,
        reason: RejectReason,
    },
}
#[derive(Debug, PartialEq)]
pub enum RejectReason {
    ZeroPrice,
    ZeroQuantity,
    DuplicateId,
    UnknownId,
}

#[derive(Debug, PartialEq, Copy, Clone)]
pub enum Command {
    Limit {
        id: OrderId,
        side: Side,
        price: Price,
        quantity: Quantity,
    },
    Cancel {
        id: OrderId,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TraderId(pub u64);

/// Which stock: 0 for the first. The market knows how many there are, not what they are called.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StockId(pub usize);

/// Why the market said no. A refused request changes nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Refusal {
    ZeroPrice,
    ZeroQuantity,
    /// Price times quantity does not fit in a `u64`.
    TooLarge,
    NotEnoughCash,
    NotEnoughShares,
    /// In one stock.
    TooManyOrders,
    /// `order` is the trader's own waiting order that is in the way.
    WouldTradeWithYourself {
        order: OrderId,
    },
    /// Someone else's order, or one that is not waiting.
    NotYourOrder,
    BadName,
    NameTaken,
    MarketFull,
    UnknownTrader,
    UnknownStock,
}
