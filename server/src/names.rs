//! Made-up names for visitors, such as "Amber Otter 42". Nobody types one on the public copy, so none is rude.

use exchange::generator::Random;

// Up to 8 letters each, so that a name always fits in the market's 20. Any pair has to sound friendly.
const FIRST: [&str; 30] = [
    "Amber", "Autumn", "Brave", "Bright", "Calm", "Cheery", "Clever", "Copper", "Coral", "Cosy",
    "Daring", "Eager", "Frosty", "Gentle", "Golden", "Happy", "Jolly", "Kindly", "Lively", "Lucky",
    "Merry", "Misty", "Nimble", "Polite", "Quiet", "Sandy", "Silver", "Speedy", "Sunny", "Wise",
];
const SECOND: [&str; 30] = [
    "Badger", "Beaver", "Bison", "Camel", "Dolphin", "Falcon", "Ferret", "Fox", "Gecko", "Hamster",
    "Hare", "Hedgehog", "Ibex", "Koala", "Lemur", "Lynx", "Marten", "Meerkat", "Mole", "Newt",
    "Otter", "Panda", "Penguin", "Puffin", "Rabbit", "Seal", "Squirrel", "Tortoise", "Walrus",
    "Wombat",
];

/// It may be taken already: there are 81,000.
pub fn made_up(random: &mut Random) -> String {
    let mut pick = |words: &[&'static str]| words[random.below(words.len() as u64) as usize];
    let (first, second) = (pick(&FIRST), pick(&SECOND));
    let number = 10 + random.below(90);
    format!("{first} {second} {number}")
}
