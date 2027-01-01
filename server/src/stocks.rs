//! The stocks on the market, all made up. The engine only knows how many there are.

use exchange::types::Price;

pub struct Stock {
    pub code: &'static str,
    pub name: &'static str,
    /// Where the market maker's middle price starts. "Change" on the page is measured from here.
    pub opening: Price,
}

/// The place in the list is the `StockId`.
pub const STOCKS: [Stock; 8] = [
    stock("TDW", "Tidewrack Energy", 10_000),
    stock("QFP", "Quillfeather Paper", 4_210),
    stock("MBY", "Marrowby Foods", 1_840),
    stock("LRK", "Larkspire Rail", 7_625),
    stock("CKM", "Copperknoll Mining", 15_480),
    stock("NBH", "Nettlebank Homes", 3_350),
    stock("SKM", "Skerrymoor Shipping", 21_200),
    stock("BCM", "Brindlecombe Motors", 6_175),
];

const fn stock(code: &'static str, name: &'static str, opening: u64) -> Stock {
    Stock {
        code,
        name,
        opening: Price(opening),
    }
}
