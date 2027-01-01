//! Times a running market from outside: `time_web <address>`, such as `time_web 127.0.0.1:18133`.
//! `time_web <address> watch 10 100 1000` does it with that many more pages open that only watch.
//!
//! A black box: it connects as browsers do and knows only the messages, never the server's own code. Point it at a fresh
//! release server started for the purpose, never at the live one, because it joins hundreds of made-up people.
//!
//! It runs on the same machine as the server, so the two compete for the processor and there is no real network.

use std::collections::VecDeque;
use std::error::Error;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async_with_config};

const RUNS: usize = 5;
const RUN_TIME: Duration = Duration::from_secs(2);
/// How many waiting orders someone keeps before cancelling the oldest.
const ORDERS_KEPT: usize = 5;

/// Errors must be `Send` and `Sync` to come back from another task.
type Failure = Box<dyn Error + Send + Sync>;

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (address, timed) = match args.as_slice() {
        [address] => (address, time_server(address).await),
        [address, "watch", pages @ ..] if !pages.is_empty() => {
            (address, time_watched(address, pages).await)
        }
        _ => {
            eprintln!("usage: time_web <address> [watch <pages>...]");
            return ExitCode::FAILURE;
        }
    };
    match timed {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{address}: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn time_server(address: &str) -> Result<(), Failure> {
    println!("Response time: 10 people, one request at a time each");
    let mut runs = Vec::new();
    for run in 0..RUNS {
        let mut seen = crowd(address, 10, 1, run).await?;
        seen.times.sort();
        let at = |share: f64| micros(seen.times[((seen.times.len() - 1) as f64 * share) as usize]);
        println!(
            "run {}: median {:.0} us, 99th percentile {:.0} us, slowest {:.0} us ({} requests, {} refused, {} busy, {} people dropped)",
            run + 1,
            at(0.5),
            at(0.99),
            at(1.0),
            seen.times.len(),
            seen.refused,
            seen.busy,
            seen.dropped
        );
        runs.push([at(0.5), at(0.99), at(1.0)]);
    }
    for (place, name) in ["response median", "response 99th", "response slowest"]
        .into_iter()
        .enumerate()
    {
        let middle = middle(runs.iter().map(|run| run[place]).collect());
        println!("{name}: {middle:.0} us");
    }

    println!("Throughput: 50 people, up to 10 requests in flight each");
    let mut speeds = Vec::new();
    let mut dropped = 0;
    for run in 0..RUNS {
        let seen = crowd(address, 50, 10, RUNS + run).await?;
        let speed = seen.accepted as f64 / RUN_TIME.as_secs_f64();
        println!(
            "run {}: {speed:.0} accepted per second ({} refused and {} busy not counted, {} people dropped)",
            run + 1,
            seen.refused,
            seen.busy,
            seen.dropped
        );
        speeds.push(speed);
        dropped += seen.dropped;
    }
    println!("throughput: {:.0} per second", middle(speeds));
    println!("dropped: {dropped} people");
    Ok(())
}

/// The same two tests, once each, for each number of watching pages.
async fn time_watched(address: &str, sizes: &[&str]) -> Result<(), Failure> {
    for (step, size) in sizes.iter().enumerate() {
        let pages: usize = size.parse()?;
        let mut watching = Vec::new();
        for _ in 0..pages {
            let mut socket = open(address).await?;
            // Reads everything as a page would, but does nothing with it. Ends if the server cuts it off.
            watching.push(tokio::spawn(async move {
                while let Some(Ok(message)) = socket.next().await {
                    if message.is_close() {
                        break;
                    }
                }
            }));
        }

        let mut answers = crowd(address, 10, 1, 100 + step).await?;
        answers.times.sort();
        let typical = micros(answers.times[answers.times.len() / 2]);
        let busy = crowd(address, 50, 10, 200 + step).await?;
        let accepted = busy.accepted as f64 / RUN_TIME.as_secs_f64();

        let cut_off = watching.iter().filter(|page| page.is_finished()).count();
        watching.iter().for_each(|page| page.abort());
        println!(
            "watching {pages}: {typical:.0} us typical, {accepted:.0} accepted/s, {} dropped",
            cut_off + answers.dropped + busy.dropped
        );
    }
    Ok(())
}

/// Connects as a page does.
async fn open(address: &str) -> Result<WebSocketStream<MaybeTlsStream<TcpStream>>, Failure> {
    let mut request = format!("ws://{address}/ws").into_client_request()?;
    request
        .headers_mut()
        .insert("Origin", format!("http://{address}").parse()?);
    // `true` sends each request at once, as browsers do.
    let (socket, _) = connect_async_with_config(request, None, true).await?;
    Ok(socket)
}

fn micros(time: Duration) -> f64 {
    time.as_secs_f64() * 1e6
}

/// The middle one of an odd number of figures.
fn middle(mut figures: Vec<f64>) -> f64 {
    figures.sort_by(f64::total_cmp);
    figures[figures.len() / 2]
}

/// What came back during one run.
#[derive(Default)]
struct Seen {
    times: Vec<Duration>,
    accepted: usize,
    refused: usize,
    busy: usize,
    /// People the server cut off, which it does to anyone who falls too far behind.
    dropped: usize,
}

/// Lets this many people trade at once for one run, each on their own connection.
async fn crowd(address: &str, people: usize, window: usize, run: usize) -> Result<Seen, Failure> {
    let mut joined = Vec::new();
    for number in 0..people {
        joined.push(Person::join(address, &format!("run {run} no {number}"), number).await?);
    }

    let end = Instant::now() + RUN_TIME;
    let tasks: Vec<_> = joined
        .into_iter()
        .map(|person| tokio::spawn(person.trade(window, end)))
        .collect();

    let mut all = Seen::default();
    for task in tasks {
        let seen = task.await?;
        all.times.extend(seen.times);
        all.accepted += seen.accepted;
        all.refused += seen.refused;
        all.busy += seen.busy;
        all.dropped += seen.dropped;
    }
    if all.accepted == 0 {
        return Err("nothing was accepted, so there is nothing to time".into());
    }
    Ok(all)
}

struct Person {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    /// Each stock's opening price.
    openings: Vec<u64>,
    random: u64,
    /// Orders that may still be waiting, oldest first.
    orders: VecDeque<Value>,
}

impl Person {
    async fn join(address: &str, name: &str, number: usize) -> Result<Self, Failure> {
        let mut person = Self {
            socket: open(address).await?,
            openings: Vec::new(),
            // The same seed every time, so every run sends the same orders in the same order.
            random: number as u64 + 1,
            orders: VecDeque::new(),
        };

        person.send(json!({"type": "join", "name": name})).await?;
        loop {
            let message = person.receive().await?;
            match message["type"].as_str() {
                Some("stocks") => {
                    let stocks = message["stocks"].as_array().ok_or("no stocks")?;
                    person.openings = stocks
                        .iter()
                        .filter_map(|stock| stock["opening"].as_u64())
                        .collect();
                }
                Some("account") => return Ok(person),
                Some("refused") => return Err(format!("could not join: {message}").into()),
                _ => {}
            }
        }
    }

    /// Trades until the end, or until the connection fails.
    async fn trade(mut self, window: usize, end: Instant) -> Seen {
        let mut seen = Seen::default();
        if self.try_trade(window, end, &mut seen).await.is_err() {
            seen.dropped = 1;
        }
        seen
    }

    /// Keeps `window` requests in flight until the end, then waits for the answers still to come.
    async fn try_trade(
        &mut self,
        window: usize,
        end: Instant,
        seen: &mut Seen,
    ) -> Result<(), Failure> {
        // Answers come back in the order the requests went out.
        let mut sent = VecDeque::new();
        loop {
            while sent.len() < window && Instant::now() < end {
                let request = self.next_request();
                sent.push_back(Instant::now());
                self.send(request).await?;
            }
            if sent.is_empty() {
                break;
            }

            let message = self.receive().await?;
            match message["type"].as_str() {
                Some("placed") => {
                    self.orders.push_back(message["order"].clone());
                    seen.accepted += 1;
                }
                Some("cancelled") => seen.accepted += 1,
                Some("refused") if message["message"] == "The market is busy. Try again." => {
                    seen.busy += 1;
                }
                Some("refused") => seen.refused += 1,
                // Prices, trades and accounts arrive all the time. They are read, but they are not answers.
                _ => continue,
            }
            let started = sent.pop_front().ok_or("an answer to nothing")?;
            seen.times.push(started.elapsed());
        }

        // Leave nothing behind for the next run.
        while let Some(order) = self.orders.pop_front() {
            self.send(json!({"type": "cancel", "order": order})).await?;
            while !matches!(
                self.receive().await?["type"].as_str(),
                Some("cancelled" | "refused")
            ) {}
        }
        Ok(())
    }

    /// Cancels the oldest order if there are enough waiting, or places a small one near the opening price.
    fn next_request(&mut self) -> Value {
        if self.orders.len() >= ORDERS_KEPT {
            return json!({"type": "cancel", "order": self.orders.pop_front()});
        }
        let stock = self.below(self.openings.len() as u64);
        let price = self.openings[stock as usize] - 20 + self.below(41);
        let side = if self.below(2) == 0 { "buy" } else { "sell" };
        let quantity = 1 + self.below(3);
        json!({"type": "place", "stock": stock, "side": side, "price": price, "quantity": quantity})
    }

    /// A number from 0 up to, but not including, `limit`.
    fn below(&mut self, limit: u64) -> u64 {
        // SplitMix64, as in the library's generator, which this program does not use.
        self.random = self.random.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.random;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % limit
    }

    async fn send(&mut self, message: Value) -> Result<(), Failure> {
        Ok(self.socket.send(Message::text(message.to_string())).await?)
    }

    async fn receive(&mut self) -> Result<Value, Failure> {
        loop {
            match self.socket.next().await {
                Some(Ok(Message::Text(text))) => return Ok(serde_json::from_str(&text)?),
                Some(Ok(Message::Close(_))) | None => {
                    return Err("the server closed a connection".into());
                }
                Some(Ok(_)) => {}
                Some(Err(error)) => return Err(error.into()),
            }
        }
    }
}
