//! Public demo, task 2: made-up names. Run with `cargo test -p market-server --test names`.

use std::collections::HashSet;

use exchange::generator::Random;
use market_server::names::made_up;

#[test]
fn names_fit_and_rarely_repeat() {
    let mut random = Random::new(1);
    let names: Vec<String> = (0..10_000).map(|_| made_up(&mut random)).collect();
    for name in &names {
        assert!((2..=20).contains(&name.len()), "{name}");
        let parts: Vec<&str> = name.split(' ').collect();
        let [first, second, number] = parts[..] else {
            panic!("{name} should have three parts");
        };
        for word in [first, second] {
            assert!(word.starts_with(|letter: char| letter.is_ascii_uppercase()));
            assert!(word[1..].chars().all(|letter| letter.is_ascii_lowercase()));
        }
        assert!(
            (10..100).contains(&number.parse::<u32>().unwrap()),
            "{name}"
        );
    }
    let different: HashSet<&String> = names.iter().collect();
    assert!(different.len() >= 5_000, "only {}", different.len());
}
