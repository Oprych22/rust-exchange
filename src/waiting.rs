//! Every waiting order of one book in one list, and the queues that run through it.
//!
//! In a queue, each order holds the place of the one before it and the one after it (C#: a `LinkedList`, but with places
//! in a `List` instead of references). So an order can leave the middle of a queue without looking at the rest. The place
//! of an order that has gone is used again, so a busy book soon stops asking the system for memory.

use crate::types::{OrderId, Price, Quantity, Side};

/// Where an order is in the list. A `u32` is half the size of a `usize`, so more orders fit in the processor's cache.
pub type Place = u32;

/// Means "no order". An `Option<u32>` would take twice the room.
pub const NONE: Place = Place::MAX;

pub struct Order {
    pub id: OrderId,
    pub price: Price,
    pub quantity: Quantity,
    pub side: Side,
    before: Place,
    /// For a free place, the next free one.
    after: Place,
}

/// The orders waiting at one price, earliest first.
pub struct Queue {
    first: Place,
    last: Place,
}

impl Queue {
    pub fn new() -> Self {
        Self {
            first: NONE,
            last: NONE,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.first == NONE
    }

    /// The earliest order. Only for a queue that is not empty.
    pub fn first(&self) -> Place {
        self.first
    }
}

pub struct Waiting {
    orders: Vec<Order>,
    first_free: Place,
}

impl Waiting {
    pub fn new() -> Self {
        Self {
            orders: Vec::new(),
            first_free: NONE,
        }
    }

    pub fn get(&self, place: Place) -> &Order {
        &self.orders[place as usize]
    }

    pub fn get_mut(&mut self, place: Place) -> &mut Order {
        &mut self.orders[place as usize]
    }

    /// Adds an order at the back of `queue` and returns its place.
    pub fn push(
        &mut self,
        queue: &mut Queue,
        id: OrderId,
        side: Side,
        price: Price,
        quantity: Quantity,
    ) -> Place {
        let order = Order {
            id,
            price,
            quantity,
            side,
            before: queue.last,
            after: NONE,
        };

        let place = if self.first_free == NONE {
            assert!(self.orders.len() < NONE as usize, "the book is full");
            self.orders.push(order);
            (self.orders.len() - 1) as Place
        } else {
            let place = self.first_free;
            self.first_free = self.get(place).after;
            *self.get_mut(place) = order;
            place
        };

        if queue.last == NONE {
            queue.first = place;
        } else {
            self.get_mut(queue.last).after = place;
        }
        queue.last = place;
        place
    }

    /// Takes the order at `place` out of `queue`, which must be the queue it is in, by joining its neighbours together.
    pub fn remove(&mut self, queue: &mut Queue, place: Place) {
        let Order { before, after, .. } = *self.get(place);

        if before == NONE {
            queue.first = after;
        } else {
            self.get_mut(before).after = after;
        }
        if after == NONE {
            queue.last = before;
        } else {
            self.get_mut(after).before = before;
        }
        self.free(place);
    }

    /// Takes out an order that has others both before and after it, which leaves its queue's ends as they were. Returns
    /// false, having done nothing, if the order is at an end.
    pub fn remove_from_middle(&mut self, place: Place) -> bool {
        let Order { before, after, .. } = *self.get(place);
        if before == NONE || after == NONE {
            return false;
        }
        self.get_mut(before).after = after;
        self.get_mut(after).before = before;
        self.free(place);
        true
    }

    /// Lets the place be used again.
    fn free(&mut self, place: Place) {
        self.get_mut(place).after = self.first_free;
        self.first_free = place;
    }

    /// The quantity waiting in the whole queue.
    pub fn total(&self, queue: &Queue) -> u64 {
        let mut total = 0;
        let mut place = queue.first;
        while place != NONE {
            let order = self.get(place);
            total += u64::from(order.quantity.0);
            place = order.after;
        }
        total
    }
}
