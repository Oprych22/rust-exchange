//! The most visitors the public copy allows, for a minute: `time_visitors <address> [seconds]`.
//!
//! 100 pages from 20 pretend addresses. Each visitor trades on one page, about once a second, and watches on the other
//! four. Point it at a fresh public server started for the purpose, never at the live one.

use std::error::Error;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const VISITORS: u8 = 20;
const PAGES_EACH: u8 = 5;

type Failure = Box<dyn Error + Send + Sync>;

/// What one page saw.
struct Seen {
    bytes: usize,
    answers: Vec<Duration>,
    refused: usize,
}

#[tokio::main]
async fn main() -> ExitCode {
    let mut arguments = std::env::args().skip(1);
    let address = arguments.next();
    let seconds = arguments.next().map_or(Ok(60), |text| text.parse::<u64>());
    let (Some(address), Ok(seconds)) = (address, seconds) else {
        eprintln!("usage: time_visitors <address> [seconds]");
        return ExitCode::FAILURE;
    };
    match visit(&address, Duration::from_secs(seconds)).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{address}: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn visit(address: &str, time: Duration) -> Result<(), Failure> {
    let end = Instant::now() + time;
    let mut pages = Vec::new();
    for visitor in 1..=VISITORS {
        for page in 0..PAGES_EACH {
            let address = address.to_string();
            pages.push(tokio::spawn(open(address, visitor, page == 0, end)));
        }
    }
    let (mut bytes, mut answers, mut refused) = (0, Vec::new(), 0);
    for page in pages {
        let seen = page.await??;
        bytes += seen.bytes;
        answers.extend(seen.answers);
        refused += seen.refused;
    }
    answers.sort();
    let slowest = answers.last().ok_or("nobody traded")?;
    println!(
        "{} pages: {:.2} Mbit/s in all. {} answers ({refused} refused), typical {:.1} ms, slowest {:.1} ms.",
        u32::from(VISITORS) * u32::from(PAGES_EACH),
        bytes as f64 * 8.0 / 1e6 / time.as_secs_f64(),
        answers.len(),
        answers[answers.len() / 2].as_secs_f64() * 1e3,
        slowest.as_secs_f64() * 1e3,
    );
    Ok(())
}

async fn open(address: String, visitor: u8, trades: bool, end: Instant) -> Result<Seen, Failure> {
    let mut request = format!("ws://{address}/ws").into_client_request()?;
    let headers = request.headers_mut();
    headers.insert("Origin", format!("http://{address}").parse()?);
    headers.insert("CF-Connecting-IP", format!("192.0.2.{visitor}").parse()?);
    let (mut socket, _) = connect_async(request).await?;
    if trades {
        socket.send(Message::text(r#"{"type":"start"}"#)).await?;
    }

    let mut seen = Seen {
        bytes: 0,
        answers: Vec::new(),
        refused: 0,
    };
    let mut turns = tokio::time::interval(Duration::from_secs(1));
    let (mut turn, mut asked) = (usize::from(visitor), None);
    while Instant::now() < end {
        tokio::select! {
            _ = turns.tick(), if trades && asked.is_none() => {
                turn += 1;
                // A price that always trades at once: far above or far below.
                let (side, price) = if turn.is_multiple_of(2) { ("buy", 30_000) } else { ("sell", 100) };
                let order = json!({"type": "place", "stock": turn % 8, "side": side, "price": price, "quantity": 1});
                asked = Some(Instant::now());
                socket.send(Message::text(order.to_string())).await?;
            }
            message = socket.next() => {
                let Message::Text(text) = message.ok_or("the server closed a page")?? else { continue };
                seen.bytes += text.len();
                let message: Value = serde_json::from_str(&text)?;
                let kind = message["type"].as_str();
                if kind == Some("full") {
                    return Err("the market was full".into());
                }
                if let (Some("placed" | "refused"), Some(since)) = (kind, asked) {
                    seen.answers.push(since.elapsed());
                    seen.refused += usize::from(kind == Some("refused"));
                    asked = None;
                }
            }
        }
    }
    Ok(seen)
}
