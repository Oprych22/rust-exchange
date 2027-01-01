# How the exchange got faster

This is a small stock exchange in Rust. The engine keeps the orders that are waiting and matches each new one against them.
The first version was written to be correct and simple. On 2026-12-29 we made it about 3 to 4 times faster, one change at a time,
without changing a single thing it does. Then we did the same for [the market around it](#the-market-around-the-engine), which became 2.8 times faster.

This page explains what we looked at, what worked and what did not. Every figure, with the commands to repeat it, is in the
[speed record](speed.md).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/time-dark.svg">
  <img src="charts/time-light.svg" alt="Time for one command in each version. The table below has the figures.">
</picture>

| Version | Mixed orders | Busy, deep book |
|---|---|---|
| First version | 100 ns | 94 ns |
| 1. Quicker hash | 80 ns | 75 ns |
| 2. Linked orders | 59 ns | 60 ns |
| 3. Sorted prices | 37 ns | 39 ns |
| 4. Skip a search | 40 ns | 30 ns |
| 5. Better mixing | 38 ns | 29 ns |
| 6. List for recent ids | 33 ns | 24 ns |

A nanosecond (ns) is a billionth of a second. At 33 ns a command, one processor core gets through about 30 million a second.

## How we measured

**Two files of a million commands each**, made by a random generator that always gives the same orders:

- **Mixed orders:** many trades, and about a third of commands refused, mostly cancels of orders that have already finished.
- **Busy, deep book:** about 50 orders waiting at each of 200 prices, and most orders cancelled rather than traded. This is
  closer to a real exchange.

**Taking turns.** We built every version again and ran them one after another, three times round, on the same machine. The
charts use the middle result of the three. The machine is an Intel Core i5-9500 home server that runs other things too, so differences under about 5%
mean nothing here.

**Counting, not only timing.** Timing says that something got faster, not why. So we also ran each version in Valgrind, which
simulates a processor and counts three things:

- **Instructions:** how much work there is.
- **Cache misses:** how often the processor needs something it does not have close by, and has to wait for it.
- **Wrong guesses:** a processor guesses which way each `if` will go and starts on that work early. A wrong guess throws the work away.

**Checking that nothing broke.** The first version is still in [`tests/simple_book`](../tests/simple_book/mod.rs). A test
gives both books the same random orders and compares every event after every command.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/work-dark.svg">
  <img src="charts/work-light.svg" alt="Instructions, cache misses and wrong guesses for one command in each version, on the busy input. The speed record has the figures.">
</picture>

## What worked

### 1. A quicker hash

The engine finds an order by its id in a `HashMap`. Rust's normal hash is built so that nobody can choose keys that clash on
purpose and slow the map down. That protection took a quarter to a third of all instructions, to hash one number.

The market gives out its own ids, so nobody can choose them. We replaced the hash with one multiplication
([`src/id_hash.rs`](../src/id_hash.rs)). **It does less work:** instructions fell, and the other two counts hardly moved.

### 2. Orders linked to their neighbours

To cancel an order, the first version read the queue at its price from the front until it found it. On the mixed orders, that walk
caused about 80% of the cache misses.

Now each order knows the one before it and the one after it ([`src/waiting.rs`](../src/waiting.rs)), and the id leads straight
to the order. Taking it out means joining its two neighbours together. **It makes fewer trips to memory.**

### 3. Prices in a sorted list

Each side's prices were in a `BTreeMap`. Finding a price means choosing a branch several times, and which way to go is
close to random, so the processor kept guessing wrong.

A plain sorted `Vec` can be searched with almost no branches. The best price goes last, because the end of a `Vec` is the
cheapest place to look at and change. **It makes fewer wrong guesses.**

This one has a limit. Adding a price in the middle moves everything after it, so with about 10,000 prices in use the list is six times
slower than the tree. Up to about 1,000 prices, it is the better choice.

### 4. Skipping a search

When a cancelled order has others both before and after it, the queue's two ends stay as they were. So there is no need to
find the price at all. **It skips work.** This helps the busy book a lot and the mixed orders not at all.

### 5. Better mixing in the hash

A review of change 1 found that ids with a pattern, such as multiples of a large power of two, would crowd into a few places in the map.
Mixing the bits better fixed that. The two normal files run at the same speed, but one with such ids went from 15 to 34 million commands a second.

### 6. A list for recent ids

The map was now the biggest single cost. The market's ids count up: 1, 2, 3 and so on. So for recent ids there is no need for a map: the id says which
position in a list to look at ([`src/ids.rs`](../src/ids.rs)). Older ids, and any that jump far ahead, still use the map, so
every id works and the list cannot grow without end. **It does less work and makes fewer trips to memory.**

It has a cost too. Each time 262,144 ids have gone by, the list starts again, and that one order takes up to 0.67 ms. The slowest order before this change
took 0.16 ms.

## What did not work

**Our own hash table.** Before the list, we wrote a small hash table made for this one job. It ran fewer instructions than
Rust's map, so it should have been faster. On the mixed orders it was slower: 47 ns against 38.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/own-table-dark.svg">
  <img src="charts/own-table-light.svg" alt="Rust's map, our own table and the list compared on instructions, wrong guesses and time. Our own table has fewer instructions than Rust's map, more wrong guesses and more time.">
</picture>

It looked at one slot at a time. Whether it would have to look at a second one was close to random, and each wrong guess cost
more than the instructions saved. Rust's map looks at 16 slots at once, so it rarely has to guess. We tried emptier tables,
a loop with one test instead of two, and using the id itself as the slot number. None of them fixed it.

**Compiler settings.** Asking the compiler to optimise the whole program as one piece made no difference beyond the noise, so
we left the settings alone.

## The market around the engine

The engine is only one part. Around it, the market checks each request, sets cash and shares aside, and settles the trades. All of
that together took 308 ns a request with the first engine and 241 ns with the latest. An engine 3 to 4 times faster made the whole
market only about 1.3 times faster, because most of the time was now spent outside the engine. So that was the next place to look.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/market-dark.svg">
  <img src="charts/market-light.svg" alt="Time, instructions, cache misses and wrong guesses for one request to the whole market, before and after each of changes 7 to 10. The speed record has the figures.">
</picture>

- **7. Traders in a list, and 8. order owners in a list.** Both were in a `HashMap` with Rust's normal hash, which was close to half of all the
  work. Both kinds of id count up, so the ideas from the engine worked again. **Less work:** 244 to 161 ns.
- **9. Each trader's orders kept by stock.** The market looked through all of a trader's orders, in every stock, for each new
  order, trade and cancel. Now an order's id leads straight to one short list. **Fewer trips to memory:** 161 to 93 ns, the biggest gain of the four.
- **10. Skip a check.** The market refuses an order that would trade with the same person's own. That can only happen if the order would
  trade at all, so it now looks at the best price first. **It skips work:** 93 to 87 ns.

The market from before these changes is kept too, in [`tests/simple_market`](../tests/simple_market/mod.rs), and a test compares every answer.

## Many people watching

Over the web, a typical answer still took about 0.3 ms, thousands of times longer than all of this. The market was never what a person waits
for. So next we tested the whole server with more and more pages open that only watch.

| Pages watching | Requests accepted a second, before | After |
|---|---|---|
| 10 | 10,682 | 109,518 |
| 100 | 5,116 | 105,766 |
| 1,000 | 896 | 85,296 |

**What was wrong:** every trade went to every open page as its own message, so the work was trades times pages.

**11. The same news for everyone.** Now the server writes the news down once, ten times a second, and sends every page that same text. A page that
cannot keep up skips to the newest. The price of this is that a trade reaches other people's pages up to a tenth of a second later. The test program shares the machine and also
has less to read now, so part of the gain is its own.

**See it yourself:** the market screen has a stress test. It lets up to 10,000 made-up traders loose on the market, and shows how many requests and trades it gets through.
On our machine that is about 2 million requests and 800,000 trades a second.

## Room for many more

**12. Memory only for what is used.** Every trader had a place in memory for every stock, even ones they never touched. For a million traders and 5,000 stocks
that comes to about 240 GB. Now a place is made when a trader's first order in a stock is accepted. The same size, after 5 million requests, takes 1.2 GB on our machine.

This one is not free. When traders keep coming back to the same few stocks, a request takes 13 to 33% longer. We tried two ways to win that back and
neither did. We kept the change, because the old way could not reach that size at all.

It also turned up a mistake of ours: the test read its memory after the market was already gone, so it had been reporting far too little.

## Who did what

This is a project for learning Rust. In the first engine, Michael wrote the types, the waiting orders and the matching. Claude
Code, an AI coding tool, wrote the cancels and the file reader. It also wrote and measured the speed changes on this page, at his request.
Michael reviewed the code at every commit.

The charts are drawn by [`docs/charts.py`](charts.py) from [`speed-by-version.csv`](speed-by-version.csv).
