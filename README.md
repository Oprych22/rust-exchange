# Rust exchange

A small stock exchange in Rust: a matching engine, a live market in the browser, and bots that trade on it. The engine
started simple and correct, then became 3 to 4 times faster, and the market around it 2.8 times faster, one measured change at a time. With 1,000 pages open, the server now takes about 95 times
as many orders as before.

**Try it: [exchange.bromputers.co.uk](https://exchange.bromputers.co.uk).** Trade against 18 bots with made-up money. A new market starts every day at 04:00 UK time.

![The market screen: eight made-up stocks with their prices, a stress test with 10,000 made-up traders, and the bots](docs/market.png)

## How it got faster

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/charts/time-dark.svg">
  <img src="docs/charts/time-light.svg" alt="Time for one command in each version, from the first to the sixth change.">
</picture>

**[Read how the exchange got faster](docs/how-it-got-faster.md):** what we measured, why each change helped, what each one costs, and the
idea that did less work but took longer. Every figure and the command behind it is in the [speed record](docs/speed.md).

## How it works

```
browser  ->  web server  ->  one market thread  ->  market  ->  order book
             WebSocket       requests wait          accounts     matches at the best
             (tokio, axum)   in one queue           and checks   price, earliest first
```

| Part | Where |
|---|---|
| The order book: best price first, then earliest first. Standard library only | `src/book.rs`, `src/waiting.rs`, `src/ids.rs` |
| The market: who owns what, checks and settling trades | `src/market.rs`, `src/accounts.rs` |
| The web server, market maker and bots | `server/src` |
| The page, in plain JavaScript | `server/page` |

All the trading happens on one thread, so two orders can never change a book at the same moment and no locks are needed there. The engine knows
nothing about people, the web or the time, so it can be tested and timed by itself.

## How it is checked

- **Against the first version:** the simple first book is kept in `tests/simple_book`. Both books get the same random orders,
  and every event must match. The market from before its own speed work is in `tests/simple_market` and is compared the same way.
- **Rules that always hold:** over random orders, no shares or cash appear or disappear, and no trade is worse than either
  side's limit.
- **In a real browser:** a script joins the market, trades and checks the page on computer and phone sizes.

## Run it

Needs [Rust](https://rustup.rs) 1.100 or later.

```bash
cargo run --release -p market-server        # then open http://127.0.0.1:8132 and turn on the bots or a stress test
cargo run -- examples/spec.csv --events     # or run a file of orders through the engine
```

```bash
cargo test --workspace                      # every test but the browser one
./speed.sh                                  # the speed figures on your machine (Linux)
npm install --no-save playwright-core && cargo build -p market-server && node server/tests/page.cjs    # needs Chrome
```

## Known limits

- Everything is in memory: a restart starts a new market.
- The market runs on one processor core. It keeps a little memory for every stock a trader has ever used, and never gives it back.
- There are no passwords. Run by itself it has no limit on requests either, so keep it on your own machine or network. The public site is the same
  program with `MARKET_PUBLIC=1`, which adds limits for each visitor (`server/src/visitors.rs`) and expects a Cloudflare Tunnel in front.
- Only limit orders, whole numbers of shares and made-up money.
- An order at a new price is slow once a stock has many thousands of prices in use. The speed page says when, and why it is
  worth it.

## How AI was used

I built this in December 2026 to learn Rust, with Claude Code. I wrote the engine's types, the waiting orders and the matching. Claude Code
wrote the tests, the cancels, the file reader, the web market, the bots, the public site and the speed changes. I chose what to build and approved
the designs, and I reviewed the code at every commit.

This is a copy without its history. The private repository also has the working notes.

## Licence

[MIT](LICENSE). The Mukta font is under the [SIL Open Font License](server/page/mukta-LICENSE.txt).
