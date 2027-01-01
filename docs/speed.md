# Speed record

Every change made for speed gets a row, including the ones that did not help. The story with charts is in
[How the engine got faster](how-it-got-faster.md).

## How to run it

`./speed.sh` builds everything, runs all three tests and adds the figures to `docs/speed-history.csv` with the date, commit
and load. **Run it before and after every speed change and before each merge.** It takes about a minute. Put the middle
of three runs in the tables below. The first three tests show which layer a change came from:

1. **Engine:** the order book alone (`time_engine`), on both inputs, with the slowest commands.
2. **Market:** the book plus accounts, checks and settling trades, without the web (`time_market`).
3. **Web:** the whole server from outside, as browsers use it (`time_web`).
4. **Scale:** the market with more traders, stocks and prices (`time_scale`), and the server with more pages open (`time_web <address> watch`).

## Rules

1. Measure, make one change, measure again on the same machine with the same input.
2. Every test must still pass. The events must be the same as before the change.
3. Run the timing program three times with nothing else heavy running, and record the middle median.
4. Unchanged code gave medians from 9.85 to 10.21 million here, so on this server treat a change under about 5% as noise.
5. A new input or machine starts a new table. Figures from different tables are not compared.

## Server, input `mixed-1`

Machine: home server, Intel Core i5-9500 (6 cores, 9 MB L3), `powersave` governor, Rust 1.100.1, release build. It also runs
other services (load average 3 to 4 during the first figure), so this is a rough figure.

| Date | Change | Commands per second | Time per command | Against the first |
|---|---|---|---|---|
| 2026-12-29 | First version: `BTreeMap` of `VecDeque` per side, `HashMap` of ids | 10.17 million | 98 ns | 1.0x |
| 2026-12-29 | Added `best_prices` for the web page; matching code untouched | 10.63 million | 94 ns | 1.0x (within noise) |
| 2026-12-29 | Bots added (`04de39d`); matching code untouched, load average 9 | 9.78 million | 102 ns | 1.0x (within noise) |

| 2026-12-29 | Before the speed work, timed again | 9.91 million | 101 ns | 1.0x |
| 2026-12-29 | 1. Quick hash for order ids | 12.21 million | 82 ns | 1.2x |
| 2026-12-29 | 2. Waiting orders linked together, so a cancel does not search | 16.90 million | 59 ns | 1.7x |
| 2026-12-29 | 3. Each side's prices in a sorted list instead of a `BTreeMap` | 26.75 million | 37 ns | 2.7x |
| 2026-12-29 | 4. A cancel with orders on both sides skips the price search | 25.30 million | 40 ns | 2.6x |
| 2026-12-29 | 5. Better mixing in the hash, for ids with a pattern | 26.20 million | 38 ns | 2.6x |
| 2026-12-29 | Not kept: compiler settings `lto = "fat"`, `codegen-units = 1` | 25.80 million | 39 ns | within noise of 4 |
| 2026-12-29 | Not kept: our own hash table, one slot at a time | 19.90 million | 50 ns | 2.0x, slower than 5 |
| 2026-12-29 | 6. Recent ids in a list, the map only for the rest | 30.3 million | 33 ns | 3.1x |

The debug build of the first version: 0.87 million per second, about 12 times slower. Always time the release build.

```bash
cargo build --release
target/release/generate 1 1000000 > target/orders.csv
target/release/time_engine target/orders.csv
```

`mixed-1` is seed 1, 1,000,000 commands, SHA-256 starting `715d4cf93f82f55b`. If the generator changes, so does this, and
the input needs a new name. What the engine does with it: 584,225 accepted, 437,190 trades, 94,464 cancelled, 321,311
rejected.

## Server, input `busy-1`

Same machine and build. A deep book, about 50 orders at each of 200 prices, where most orders are cancelled, as on a real
exchange. Of 1,000,000 commands: 505,000 accepted, 46,658 trades, 448,799 cancelled, 46,201 rejected. Made with
`target/release/generate 1 1000000 busy > target/busy.csv`, SHA-256 starting `02c7e370c730fc69`.

| Date | Change | Commands per second | Time per command | 99% of commands within | Against the first |
|---|---|---|---|---|---|
| 2026-12-29 | Before the speed work | 10.54 million | 95 ns | 254 ns | 1.0x |
| 2026-12-29 | 1. Quick hash | 13.14 million | 76 ns | 211 ns | 1.2x |
| 2026-12-29 | 2. Linked orders | 16.54 million | 60 ns | 173 ns | 1.6x |
| 2026-12-29 | 3. Sorted list of prices | 25.70 million | 39 ns | 120 ns | 2.4x |
| 2026-12-29 | 4. Skip the price search | 33.58 million | 30 ns | 116 ns | 3.2x |
| 2026-12-29 | 5. Better mixing in the hash | 34.25 million | 29 ns | 111 ns | 3.2x |
| 2026-12-29 | Not kept: compiler settings | 34.60 million | 29 ns | 113 ns | within noise of 4 |
| 2026-12-29 | Not kept: our own hash table, one slot at a time | 38.67 million | 26 ns | not taken | 3.7x |
| 2026-12-29 | 6. Recent ids in a list, the map only for the rest | 42.6 million | 23.5 ns | 111 ns | 4.0x |

On `mixed-1` the same column went from 627 ns to 140 ns. It includes reading the clock, about 20 to 25 ns. The slowest 1 in
10,000 (1.5 to 25 us) changed from run to run too much to compare: at that size it is mostly the server doing other work.

## What made it faster (2026-12-29)

Versions 1 to 4 were timed in one session, taking turns, three runs each (load average 5 to 7). Version 5 was timed the same
way a few minutes later (load average about 4), against the first version and version 4. `./profile.sh` gave the counts.
Per command, `mixed-1` / `busy-1`:

| Version | Instructions | Cache misses (first level) | Wrong branch guesses |
|---|---|---|---|
| Before | 861 / 640 | 10.7 / 7.4 | 5.4 / 5.5 |
| 1. Quick hash | 627 / 421 | 10.7 / 7.4 | 5.2 / 5.3 |
| 2. Linked orders | 376 / 321 | 1.1 / 3.9 | 4.5 / 3.9 |
| 3. Sorted list | 211 / 258 | 1.1 / 3.6 | 2.6 / 1.0 |
| 4. Skip the search | 221 / 224 | 1.1 / 3.6 | 2.7 / 0.8 |
| 5. Better mixing, counted again | 220 / 223 | 1.1 / 3.6 | 2.6 / 0.8 |
| 6. Recent ids in a list | 186 / 184 | 0.3 / 2.4 | 2.6 / 0.7 |

The caches and guesses are simulated, not read from this processor, so trust the direction more than the exact number.

1. **Hash: less arithmetic.** Rust's normal hash resists people choosing keys that clash. That was about a quarter of all
   instructions on `mixed-1` and a third on `busy-1`, to hash one number. Now it is a multiply and a shift. Misses and
   guesses did not move, so the gain is the missing instructions. The protection is not needed because the market gives out
   the ids, and a replayed file should be one you trust; do not reuse this hash for ids that strangers choose.
2. **Linked orders: fewer trips to memory.** A cancel used to read the queue from the front until it found its order. That
   walk caused about 80% of the cache misses on `mixed-1`. Now the id leads straight to the order, which knows its two
   neighbours. This is also what helped the slow commands most: `mixed-1` went from 587 to 250 ns at 99%.
3. **Sorted list: fewer wrong guesses.** The processor guesses each branch ahead of time and throws work away when wrong.
   Searching the tree caused over half the wrong guesses on `busy-1`, because which way to turn is random. The library's
   search of a sorted list has almost no branches to guess. The best price is also just the last item.
4. **Skipping the search: work not done.** With about 50 orders at a price, nearly every cancelled order has one on each side,
   and then the queue's ends do not change. This gains 31% on `busy-1` and loses 5% on `mixed-1`, where the extra check
   rarely pays. Kept, because `busy-1` is closer to a real exchange.

5. **Better mixing: no crowding.** The review found that ids such as 1 << 40, 2 << 40 ... would share 1 in 256 of the map's
   places. `busy-1` with every id multiplied by 2^40 ran at 15.06 million before this change and 33.94 million after (the
   first version: 10.69 million). For the two normal inputs the difference is within noise.

**The cost of change 3.** Adding or removing a price in the middle of the list moves everything after it. Input: buys only, 1
order at nearly every price, 300,000 commands, no trades (a one-off file, not in `speed.sh`), change 2 against change 3:

| Prices in use on one side | Tree (change 2) | Sorted list (change 3) |
|---|---|---|
| about 1,000 | 109 ns | 116 ns |
| about 10,000 | 150 ns | 955 ns |
| about 50,000 | 205 ns | 6,538 ns |

So the list is the right choice while a stock has up to about 1,000 prices in use. The most the web market allows people is
50,000 orders in one stock (1,000 people with 50 each); if each had its own price, an order would take about 7 us.

**What is left.** On `mixed-1`, mostly wrong guesses: whether an order trades, and for how much, is random. For the market as
a whole, the engine is no longer the place to look (see "Market without the web").

## All versions in one session (2026-12-29)

The charts in the story use these: every version built again and run taking turns, three rounds, load average about 3. Same machine,
`time_engine` on `mixed-1` and `busy-1`. The middle results are in [`speed-by-version.csv`](speed-by-version.csv). The three
rounds of each kept version were within 3% of each other. `time_market` in the same session: 308 ns for the first version, 250 for version 5, 241 for version 6.

## Change 6: recent ids in a list (2026-12-29)

Timed taking turns with version 5, three runs each, load average 3 to 4, `target/release/time_engine`. Version 5 took 38
and 29 ns in that session.

The market's ids count up, so an id can say which position of a list to look at (`src/ids.rs`). There is nothing to hash or
search: 34 to 39 fewer instructions and about 1 fewer cache miss per command. Ids below the start of the list go in the map
from change 1. When the list reaches 262,144 ids, or an id jumps more than 1,024 past its end, the orders still waiting move
to the map and the list starts again at the new id. So every id still works, and the list never takes more than 1 MB per book.

**What was tried first.** A simple hash table of our own did fewer instructions than Rust's map (200 against 220 on
`mixed-1`) and was still 30% slower there. It looks at one slot at a time, and whether it must look at a second is random, so wrong guesses rose
from 2.6 to 3.5 per command. Rust's map looks at 16 slots at once. Emptier tables, one test instead of two in the loop, and
the id itself as the slot number did not fix it.

**What it costs.**

- **A pause when the list starts again.** Slowest single commands (the least of 7 runs for each command, so other programs' interruptions
  drop out): 0.67 ms on `mixed-1` and 0.34 ms on `busy-1`, once every 262,144 ids. Version 5's slowest were 0.16 and 0.06 ms, when its map
  grew. Lists of 16,384 and 65,536 paused for 0.2 to 0.3 ms, but more often, and `busy-1` took 31 and 25 ns.
- **Ids that do not count up.** `busy-1` with every id multiplied by 2^40 takes 33 ns, against 29 before, as every order goes
  through both the list and the map. After one very high id, all lower ones use the map.
- A list with no limit would reach 29 and 19 ns, but one high id would use up the memory.

## Market without the web, input `mixed-1`

Same machine, input and build. The orders are shared among 1,000 traders and 8 stocks. Finding each order's market id is
included. Of 1,000,000 requests, 193,758 traded at once, 327,504 waited, 108,864 were cancelled and 369,874 were refused.

| Date | Change | Requests per second | Time per request | Against the first |
|---|---|---|---|---|
| 2026-12-29 | First version (`260921d`), load average 11 | 3.28 million (2.77 to 3.52) | 305 ns | 1.0x |
| 2026-12-29 | Bots added (`04de39d`), load average 9 | 3.22 million | 311 ns | 1.0x |
| 2026-12-29 | Before the engine speed work, timed again | 3.20 million | 312 ns | 1.0x |
| 2026-12-29 | After engine changes 1 to 4 | 3.96 million | 253 ns | 1.2x |
| 2026-12-29 | After engine change 6 (version 5 the same session: 4.15 million, 241 ns) | 4.22 million | 237 ns | 1.3x, but within noise of 5 |
| 2026-12-29 | 7. Traders in a list | 4.74 million | 211 ns | 1.4x |
| 2026-12-29 | 8. Order owners in a list | 6.22 million | 161 ns | 1.9x |
| 2026-12-29 | 9. Each trader's orders kept by stock | 10.8 million | 93 ns | 3.3x |
| 2026-12-29 | 10. Look for the trader's own orders only when an order would trade | 11.5 million | 87 ns | 3.5x |
| 2026-12-29 | 12. Memory only for the stocks a trader uses (change 10 the same session: 98 ns), load average 14 | 10.4 million | 97 ns | 3.2x, within noise of 10 |

Up to change 6, the book was only about a third of this time, so making it 2.6 times faster could not do more than this. Change 6 made no
difference that can be measured here: the next gain for the market had to come from outside the book. Changes 7 to 10 are that.

### Changes 7 to 10: the market around the book (2026-12-29)

All five versions were timed taking turns, three rounds of 6 runs each, load average 4 to 5. The version before change 7 took 244 ns
in that session, so these four changes together made the market 2.8 times faster. The rounds of each version were within 3% of each
other. Per request, counted by `./profile.sh target/orders.csv market` (the figures are in [`speed-market.csv`](speed-market.csv)):

| Version | Time | Instructions | Cache misses (first level) | Wrong branch guesses |
|---|---|---|---|---|
| Before | 244 ns | 1,407 | 24.6 | 10.6 |
| 7. Traders in a list | 211 ns | 1,106 | 23.1 | 10.5 |
| 8. Owners in a list | 161 ns | 798 | 21.4 | 10.1 |
| 9. Orders by stock | 93 ns | 461 | 4.8 | 5.6 |
| 10. Skip a check | 87 ns | 466 | 4.5 | 5.1 |

7. **Traders in a list.** Trader ids count up from 1 and nobody leaves, so the id is a place in a list. No hash.
8. **Owners in a list.** Who placed an order was in a `HashMap` with Rust's normal hash. It is now in the list that change 6 made for
   the book (`src/ids.rs`).
9. **Orders by stock.** Every order walked through all its trader's waiting orders, in every stock, and so did every trade and cancel.
   Now each trader has one short list for each stock, an order's id leads to the right one, and inside it a search by id is quick
   because ids only go up. This is where the cache misses went.
10. **Skip a check.** An order can only meet one of the trader's own if it would trade at all, so the best price on the other side
    is looked at first. 5 to 7% in every round, close to the noise, but every round agreed.

**What it costs.** A trader's page now collects their orders from every stock and sorts them. And the owners' list starts again every
262,144 orders, as the book's does (see change 6), so there is a second such pause. Neither was timed by itself.
There was also a list for every trader in every stock, even if it was never used: about 160 GB for 1 million traders and 5,000 stocks (worked out, not
measured). Change 12 below ended that.

### Change 12: memory only for the stocks a trader uses (2026-12-29)

Made for memory, not speed. Every trader had a share balance and a list of orders in every stock, used or not: 48 bytes for each pair. Now both are in one
"holding", made when the trader's first order in that stock is accepted. Someone without a holding still has the shares they started with. An
order that is refused makes no holding, so refused orders cannot use up the memory.

`time_scale market`, taking turns with the version before, load average 12 to 14. Memory is after 500,000 requests, for the whole program:

| Traders | Stocks | Memory before | After |
|---|---|---|---|
| 1,000 | 8 | 13 MB | 13 MB |
| 100,000 | 8 | 115 MB | 99 MB |
| 1,000 | 1,000 | 91 MB | 58 MB |
| 10,000 | 5,000 | 2,355 MB | 82 MB |
| 1,000,000 | 5,000 | about 240 GB (worked out) | 407 MB, and 1,154 MB after 5 million requests |

| Traders | Stocks | Requests | Time before | After |
|---|---|---|---|---|
| 1,000 | 8 | 2 million | 112 ns | 137 ns |
| 10,000 | 8 | 2 million | 308 ns | 349 ns |
| 1,000 | 100 | 2 million | 283 ns | 376 ns |
| 10,000 | 5,000 | 1 million | 813 ns | 655 ns |

(The middle of five runs, and of three for the last row.)

- **What it costs.** 13 to 33% more time a request when each trader comes back to the same stocks, which was slower in every session. It is not only the first use: it is still
  there with 5 million requests. On `mixed-1` there is no difference beyond the noise (489 instructions, 4.4 cache misses and 5.1 wrong guesses, against 466, 4.5 and
  5.1). The likely reason is that a place used to be worked out from the two numbers, and is now found through the trader's own list, one trip to memory after another. That has
  not been confirmed.
- **Not kept: one map from trader and stock to the holding.** 110 ns on `mixed-1` against 96, up to 44 MB more, and no clear gain at the other sizes.
- **Not kept: each holding on its own cache line.** No difference beyond the noise, and up to 45 MB more.
- **Still there.** A holding is never removed, even when its orders are gone, and its list keeps its memory. Memory now grows with the stocks people have used. If
  everybody used every stock, it would be as big as before. Showing a trader their account still writes out every stock.

**How changes 7 to 12 were checked.** The market from before these changes is kept in `tests/simple_market`. `cargo test --test compare_markets`
sends both the same random requests, nonsense included, and compares every answer and what the traders involved can see.

## The whole server from outside

Same machine, release build, server started fresh. The program that sends the orders runs on the same machine, so the two
compete for the processor and there is no real network. Orders come from a fixed seed.

| Date | Change | Typical answer | 99th percentile | Slowest | Accepted per second |
|---|---|---|---|---|---|
| 2026-12-29 | First version (`260921d`), load average 11 | 316 us (315 to 572) | 2,243 us | 9,972 us | 12,635 (6,664 to 15,070) |
| 2026-12-29 | Bots added but off (`04de39d`), load average 9 | 367 us (305 to 391) | 1,825 us | 7,918 us | 11,269 (6,206 to 11,514) |

- **Answers:** 10 people, one request at a time each. **Accepted per second:** 50 people, up to 10 requests in flight each.
  About as many again were refused, mostly cancels of orders that had already traded, and are not counted.
- **These are rough.** Other projects were keeping the six cores more than busy (load average 11), and throughput more than
  doubled between runs. An earlier run at lower load reached 20,000. Compare only runs with a similar load, and take
  these again on a quiet machine before any web speed work.
- **Dropped:** people the server cut off for falling too far behind. 0 in these runs; it happened once in earlier ones.

What the first runs of this test found, both fixed before these figures:

- Every answer took 40 ms, because the system held small messages back to send them together. Sending each at once
  (`set_nodelay`) brought a typical answer to about 0.24 ms.
- Someone sending many requests was dropped, because their connection fell behind on other people's trades.

After changes 7 to 10, `./speed.sh` gave a typical answer of 287 us, a 99th percentile of 1,416 us and 13,584 accepted per second (load
average 4 to 5), much as before: nearly all of a web answer is spent outside the market.

One test had to be replaced. It checked that a connection with many requests of its own still keeps up with the news, and it traded as fast as the market could go. The
faster market outran the test's small channel in 4 of 40 runs, so a new test checks the order instead (`news_comes_before_the_next_request`) and does not depend on speed. The real server allows a connection to fall
16 times further behind, and dropped nobody in this run.

(That test is gone too, since change 11 below: nobody can be cut off for falling behind on trades any more.)

## Change 11: every page gets the same news (2026-12-29)

Every trade used to go to every open page as its own message. Now one task asks the market for news ten times a second and writes it down
once, and every page is sent that same text. A page that cannot keep up skips to the newest. Someone's own account goes only to them.

Before and after took turns, three rounds, load average 4 at the start and 9 at the end. The figures are the middle of the three.
Made with `time_web <address> watch 10 100 1000`: that many pages only watch, while 10 people trade one request at a time (answer) and then 50
people with up to 10 in flight (accepted).

| Pages watching | Answer before | Answer after | Accepted per second before | After |
|---|---|---|---|---|
| 10 | 684 us | 154 us | 10,682 | 109,518 |
| 100 | 2,633 us | 141 us | 5,116 | 105,766 |
| 1,000 | 24,629 us | 144 us | 896 | 85,296 |

- **More pages now cost little.** From 10 to 1,000 pages, the old server lost over 90% of its speed and the new one about a fifth.
- **Part of the gain is in the test.** The program that trades is on the same machine, and it has far fewer messages to read now. So do
  browsers, but on a separate machine the server's own gain could be smaller.
- **What it costs.** A trade reaches the other pages up to a tenth of a second later. In a very busy market a page sees only the newest 50
  trades, and charts keep one price a second.

## How it grows (2026-12-29)

`./speed.sh`, the middle of three runs for each size, load average about 9. `time_scale market`: 500,000 requests; traders keep up to 5 small orders near one price.
`time_scale prices`: one order at every price on both sides, and orders that move about.

| Traders | Stocks | Time per request | Memory |
|---|---|---|---|
| 1,000 | 8 | 97 ns | 13 MB |
| 10,000 | 8 | 222 ns | 26 MB |
| 100,000 | 8 | 420 ns | 115 MB |
| 1,000 | 100 | 274 ns | 88 MB |
| 1,000 | 1,000 | 398 ns | 91 MB |

| Prices in use on each side | Time per command |
|---|---|
| 100 | 42 ns |
| 1,000 | 125 ns (71 and 93 in earlier runs) |
| 10,000 | 368 ns |

There is no more work to do for each request in a bigger market, so the extra time is probably waiting for memory, as less of it fits in the processor's cache. That has not been
counted. The test program's own lists are in both figures. This was before change 12, when memory grew with traders times stocks, used or not.

**The memory figures were corrected later that day.** The program used to read its memory after the market was gone, which gave 4 to 73 MB here. In `speed-history.csv`,
the rows named `memory ...` have that mistake; the ones named `memory in use ...` do not.

## The stress test on the page (2026-12-29)

Made-up traders inside the server, sending over the same channel as people (`server/src/crowd.rs`). Middle of 7 seconds at each size, in the
same session as change 11, with one page open and the bots off:

| Traders | Requests per second | Trades per second | Typical wait | Slowest 1% |
|---|---|---|---|---|
| 100 | 2.48 million | 983,000 | 107 us | 653 us |
| 1,000 | 2.39 million | 1,021,000 | 156 us | 539 us |
| 10,000 | 1.92 million | 836,000 | 189 us | 869 us |

- **It depends on what else the server is doing.** With another project's tests running, 10,000 traders got between 0.48 and 1.4 million.
- **Waits are mostly the queue.** Up to 512 of the crowd's requests are on their way at any time. They do not include the network.
- The server used 36 MB at most.
- The market alone manages about 11.5 million a second on `mixed-1`, so most of the time here goes on passing requests and answers between threads. That is a
  guess from the two figures; it has not been profiled.

## A busier market without gaps (2027-01-01)

Home server (i5-9500), while other projects were running, `cargo run --release -p market-server --bin time_gaps`: the real market with its bots for
50 seconds, looked at every 5 ms. A gap is a stock with no bid or no offer at that moment.

| Version | Trades a second | Gaps in about 80,000 looks |
|---|---|---|
| 6 bots, a turn every 1 to 3 seconds | 1.10 | 1 |
| 18 bots, a turn every 0.8 to 2.4 seconds | 4.73 | 4 |
| The same, and the market maker puts out new offers before taking back the old ones | 4.61 | 0 |

The gaps were too few to compare closely, but `a_moving_price_never_leaves_a_stock_bare` looks without a rest and always found one before the last change.
A price that moves more than 9p at once still leaves one, as the new offers would trade with the old ones.

## The public copy, full (2027-01-01)

Home server (i5-9500), load average about 12 from other projects, the server held to one core and 512 MB. `time_visitors 127.0.0.1:8135 60`: 100 pages, the most allowed,
from 20 visitors who each trade once a second. All of it goes out over the home's upload.

| Version | Mbit/s in all | Slowest answer |
|---|---|---|
| News 4 times a second, each with the trades of the last 10 | 15.4 | 65 ms |
| News twice a second, each with the trades of the last 2 | 6.2 | 18 ms |
| The bots' scores every 5 seconds, not every second | 5.4 | 21 ms |

It used 1 second of processor time in the minute, and 21 MB. So the upload is the limit, not the server: 1,000 pages would need about 54 Mbit/s. Sending only what
changed, or compressing it, would come before more pages. These figures leave out what the tunnel adds.

## What the engine figure does not show

- On `mixed-1` about a third of the commands are rejected, mostly cancels of orders that have already finished. Those are
  cheap, so that figure flatters the engine. On `busy-1` it is about 5%.
- It times the engine alone: no reading, network or web page.
- `perf` is blocked on this server (`perf_event_paranoid` is 4), so nothing here is read from the processor's own counters.
