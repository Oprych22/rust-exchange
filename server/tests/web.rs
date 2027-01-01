//! Web market, task 5: the web server, tested from outside as a browser would use it.
//! Run with `cargo test -p market-server --test web`.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use exchange::market::Market;
use exchange::types::{Price, Quantity, Side, StockId, TraderId};
use futures_util::{SinkExt, StreamExt};
use market_server::bots::{self, Score};
use market_server::crowd::{self, Report};
use market_server::engine::{Engine, History, Request, start};
use market_server::stocks::STOCKS;
use market_server::web::{self, Mode, account_rest};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::handshake::client::generate_key;
use tokio_tungstenite::tungstenite::{Error, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async_with_config};

const PATIENCE: Duration = Duration::from_secs(5);
/// Two visitors.
const ANN: &str = "192.0.2.1";
const BOB: &str = "192.0.2.2";

/// Starts a server on a free port.
async fn serve(engine: Engine) -> SocketAddr {
    serve_with_bots(engine).await.0
}

/// Also returns the way to send scores, as the bots would. Dropping it is fine: there are just no more scores.
async fn serve_with_bots(engine: Engine) -> (SocketAddr, watch::Sender<Vec<Score>>) {
    serve_as(engine, Mode::Home).await
}

async fn serve_as(engine: Engine, mode: Mode) -> (SocketAddr, watch::Sender<Vec<Score>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (send_scores, scores) = watch::channel(Vec::new());
    let (on, _) = watch::channel(false);
    let (size, _) = watch::channel(0);
    let (send_report, report) = watch::channel(Report::default());
    tokio::spawn(crowd::run(
        engine.clone(),
        size.clone(),
        send_report,
        crowd::LONGEST,
    ));
    tokio::spawn(web::serve(
        listener,
        engine,
        bots::Controls { on, scores },
        crowd::Controls { size, report },
        mode,
    ));
    (address, send_scores)
}

async fn new_market() -> SocketAddr {
    serve(start(Market::new(STOCKS.len()))).await
}

/// One open page.
struct Browser {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    /// Every message received so far.
    seen: Vec<Value>,
}

async fn connect_from(address: SocketAddr, origin: Option<&str>) -> Result<Browser, Error> {
    connect_as(address, origin, None).await
}

/// `visitor` is the address that Cloudflare would say they come from.
async fn connect_as(
    address: SocketAddr,
    origin: Option<&str>,
    visitor: Option<&str>,
) -> Result<Browser, Error> {
    let mut request = format!("ws://{address}/ws").into_client_request().unwrap();
    if let Some(visitor) = visitor {
        request
            .headers_mut()
            .insert("CF-Connecting-IP", visitor.parse().unwrap());
    }
    if let Some(origin) = origin {
        request
            .headers_mut()
            .insert("Origin", origin.parse().unwrap());
    }
    let (socket, _) = connect_async_with_config(request, None, true).await?;
    Ok(Browser {
        socket,
        seen: Vec::new(),
    })
}

impl Browser {
    async fn open(address: SocketAddr) -> Self {
        connect_from(address, Some(&format!("http://{address}")))
            .await
            .expect("the server accepts its own page")
    }

    /// On the public copy.
    async fn visit(address: SocketAddr, visitor: &str) -> Self {
        connect_as(address, Some(&format!("http://{address}")), Some(visitor))
            .await
            .expect("the server accepts a visitor")
    }

    async fn joined(address: SocketAddr, name: &str) -> Self {
        let mut browser = Self::open(address).await;
        browser.send(json!({"type": "join", "name": name})).await;
        browser.next("account").await;
        browser
    }

    async fn send(&mut self, message: Value) {
        self.send_text(message.to_string()).await;
    }

    async fn send_text(&mut self, text: String) {
        self.socket.send(Message::text(text)).await.unwrap();
    }

    /// Places an order in the first stock.
    async fn place(&mut self, side: &str, price: u64, quantity: u64) {
        self.send(json!({"type": "place", "stock": 0, "side": side, "price": price, "quantity": quantity}))
            .await;
    }

    /// Reads on until a message passes the test.
    async fn until(&mut self, wanted: impl Fn(&Value) -> bool) -> Value {
        let search = async {
            loop {
                let message = self
                    .socket
                    .next()
                    .await
                    .expect("still open")
                    .expect("a good message");
                if let Message::Text(text) = message {
                    let value: Value = serde_json::from_str(&text).unwrap();
                    self.seen.push(value.clone());
                    if wanted(&value) {
                        return value;
                    }
                }
            }
        };
        match tokio::time::timeout(PATIENCE, search).await {
            Ok(value) => value,
            Err(_) => panic!("never came; got {:#?}", self.seen),
        }
    }

    /// Like `until`, but it may have arrived already. News and accounts come at their own pace, so a test cannot say which
    /// is first.
    async fn sees(&mut self, wanted: impl Fn(&Value) -> bool) -> Value {
        match self.seen.iter().find(|seen| wanted(seen)) {
            Some(seen) => seen.clone(),
            None => self.until(wanted).await,
        }
    }

    async fn next(&mut self, kind: &str) -> Value {
        self.until(|message| message["type"] == kind).await
    }

    /// Waits for the server to end the connection.
    async fn closed(&mut self) {
        let end = async {
            while let Some(Ok(message)) = self.socket.next().await {
                if message.is_close() {
                    break;
                }
            }
        };
        tokio::time::timeout(PATIENCE, end)
            .await
            .expect("the server closes the connection");
    }

    fn count(&self, kind: &str) -> usize {
        self.seen.iter().filter(|seen| seen["type"] == kind).count()
    }
}

async fn public_market() -> SocketAddr {
    let engine = start(Market::new(STOCKS.len()));
    serve_as(engine, Mode::Public).await.0
}

/// The status line and body of a plain GET.
async fn get(address: SocketAddr, path: &str) -> String {
    let mut stream = TcpStream::connect(address).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await.unwrap();
    // A font is not text; its headers still are.
    String::from_utf8_lossy(&answer).into_owned()
}

/// An engine played by the test, with small channels.
fn pretend_engine() -> (Engine, mpsc::Receiver<Request>) {
    let (requests, incoming) = mpsc::channel(1);
    let (updates, _) = broadcast::channel(2);
    (Engine { requests, updates }, incoming)
}

/// Waits for a new connection to ask for the trades so far, leaving other requests unanswered.
async fn asked_for_history(
    incoming: &mut mpsc::Receiver<Request>,
) -> (oneshot::Sender<History>, Vec<Request>) {
    let mut unanswered = Vec::new();
    loop {
        match incoming.recv().await.expect("the server is running") {
            Request::History { reply } => return (reply, unanswered),
            other => unanswered.push(other),
        }
    }
}

/// An account with nothing waiting: the usual 20 shares of every stock but the first.
fn account(cash: u64, first: u64) -> Value {
    let mut shares = vec![json!({"free": 20, "held": 0}); STOCKS.len()];
    shares[0]["free"] = first.into();
    json!({"type": "account", "free_cash": cash, "held_cash": 0, "shares": shares, "orders": []})
}

#[tokio::test]
async fn two_people_trade() {
    let address = new_market().await;
    let mut ann = Browser::joined(address, "Ann").await;
    let mut bob = Browser::joined(address, "Bob").await;

    ann.place("sell", 10_000, 10).await;
    let order = ann.next("placed").await["order"].clone();
    let waiting = ann.next("account").await;
    assert_eq!(
        waiting["orders"],
        json!([{"id": order, "stock": 0, "side": "sell", "price": 10_000, "left": 10}])
    );
    assert_eq!(waiting["shares"][0], json!({"free": 10, "held": 10}));

    bob.place("buy", 10_050, 10).await;
    bob.next("placed").await;
    let traded = |message: &Value| message["stocks"][0]["last"] == 10_000;
    let books = bob.sees(traded).await;
    assert_eq!(books["type"], "news");
    let time = &books["trades"][0]["time"];
    assert!(time.is_u64() && books["time"].as_u64() >= time.as_u64());
    assert_eq!(
        books["trades"],
        json!([{"number": 1, "stock": 0, "price": 10_000, "quantity": 10, "time": time}])
    );
    let (bobs, anns) = (account(900_000, 30), account(1_100_000, 10));
    bob.sees(|message| *message == bobs).await;
    ann.sees(|message| *message == anns).await;
    // Everyone gets the same news.
    assert_eq!(ann.sees(traded).await, books);
    assert_eq!(books["stocks"].as_array().unwrap().len(), STOCKS.len());
    assert_eq!(
        books["stocks"][0],
        json!({"buys": [], "sells": [], "last": 10_000, "high": 10_000, "low": 10_000, "volume": 10})
    );
    assert_eq!(
        books["stocks"][1],
        json!({"buys": [], "sells": [], "last": null, "high": null, "low": null, "volume": 0})
    );
}

#[tokio::test]
async fn an_order_can_be_cancelled() {
    let address = new_market().await;
    let mut ann = Browser::joined(address, "Ann").await;
    ann.place("buy", 9_000, 10).await;
    let order = ann.next("placed").await["order"].clone();
    ann.until(|message| message["held_cash"] == 90_000).await;

    ann.send(json!({"type": "cancel", "order": order})).await;
    assert_eq!(
        ann.next("cancelled").await,
        json!({"type": "cancelled", "order": order})
    );
    let account = ann.until(|message| message["held_cash"] == 0).await;
    assert_eq!(account["free_cash"], 1_000_000);
    assert_eq!(account["orders"], json!([]));
}

#[tokio::test]
async fn watching_needs_no_name() {
    let address = new_market().await;
    let mut ann = Browser::joined(address, "Ann").await;
    ann.place("buy", 9_000, 10).await;

    let mut watcher = Browser::open(address).await;
    let stocks = watcher.next("stocks").await;
    assert_eq!(stocks["stocks"].as_array().unwrap().len(), STOCKS.len());
    assert_eq!(
        stocks["stocks"][0],
        json!({"code": STOCKS[0].code, "name": STOCKS[0].name, "opening": STOCKS[0].opening.0})
    );
    assert_eq!(
        watcher.next("history").await,
        json!({"type": "history", "trades": [], "lines": vec![json!([]); STOCKS.len()]})
    );
    watcher
        .until(|message| message["stocks"][0]["buys"] == json!([[9_000, 10]]))
        .await;
    watcher.place("buy", 9_000, 1).await;
    assert_eq!(
        watcher.next("refused").await["message"],
        "Join the market first."
    );
    assert_eq!(watcher.count("account"), 0);
}

#[tokio::test]
async fn resume_returns_to_the_same_account() {
    let address = new_market().await;
    let mut first = Browser::open(address).await;
    first.send(json!({"type": "join", "name": "  Ann "})).await;
    let joined = first.next("joined").await;
    assert_eq!(joined["name"], "Ann");
    assert_eq!(joined["secret"].as_str().unwrap().len(), 32);
    first.place("buy", 9_000, 10).await;
    first.next("placed").await;
    drop(first);

    let mut second = Browser::open(address).await;
    second
        .send(json!({"type": "resume", "secret": "not a real one"}))
        .await;
    second.next("join_again").await;
    second
        .send(json!({"type": "resume", "secret": joined["secret"]}))
        .await;
    assert_eq!(second.next("joined").await, joined);
    let account = second.next("account").await;
    assert_eq!(account["held_cash"], 90_000);
    assert_eq!(account["orders"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn two_tabs_stay_in_step() {
    let address = new_market().await;
    let mut one = Browser::open(address).await;
    one.send(json!({"type": "join", "name": "Ann"})).await;
    let secret = one.next("joined").await["secret"].clone();
    let mut two = Browser::open(address).await;
    two.send(json!({"type": "resume", "secret": secret})).await;
    two.next("account").await;

    one.place("buy", 9_000, 10).await;
    let account = two.next("account").await;
    assert_eq!(account["held_cash"], 90_000);
    assert_eq!(account["orders"][0]["left"], 10);
}

#[tokio::test]
async fn cannot_join_twice_on_one_connection() {
    let address = new_market().await;
    let mut ann = Browser::open(address).await;
    ann.send(json!({"type": "join", "name": "Ann"})).await;
    let secret = ann.next("joined").await["secret"].clone();
    for again in [
        json!({"type": "join", "name": "Bob"}),
        json!({"type": "resume", "secret": secret}),
    ] {
        ann.send(again).await;
        assert_eq!(
            ann.next("refused").await["message"],
            "You have already joined."
        );
    }
    // The refused name is still free.
    Browser::joined(address, "Bob").await;
}

#[tokio::test]
async fn bad_messages_are_refused() {
    let address = new_market().await;
    let mut ann = Browser::joined(address, "Ann").await;
    for bad in [
        "not JSON".to_string(),
        r#"{"type": "dance"}"#.to_string(),
        r#"{"type": "place", "stock": 0, "side": "buy", "price": -1, "quantity": 1}"#.to_string(),
        r#"{"type": "place", "stock": 0, "side": "buy", "price": 100.5, "quantity": 1}"#
            .to_string(),
        format!(
            r#"{{"type": "place", "stock": 0, "side": "buy", "price": 1, "quantity": {}}}"#,
            u64::from(u32::MAX) + 1
        ),
    ] {
        ann.send_text(bad).await;
        ann.next("refused").await;
    }
    ann.place("buy", 9_000, 1).await;
    ann.next("placed").await;
}

#[tokio::test]
async fn refusals_are_explained() {
    let address = new_market().await;
    let mut ann = Browser::joined(address, "Ann").await;
    ann.place("buy", 10_000, 101).await;
    assert_eq!(
        ann.next("refused").await["message"],
        "You do not have enough free cash for that."
    );
    ann.send(json!({"type": "place", "stock": 99, "side": "buy", "price": 1, "quantity": 1}))
        .await;
    assert_eq!(
        ann.next("refused").await["message"],
        "There is no such stock."
    );
}

#[tokio::test]
async fn other_sites_cannot_connect() {
    let address = new_market().await;
    for origin in [None, Some("http://example.com"), Some("null")] {
        match connect_from(address, origin).await {
            Err(Error::Http(answer)) => assert_eq!(answer.status(), 403, "{origin:?}"),
            Err(other) => panic!("{origin:?}: {other}"),
            Ok(_) => panic!("{origin:?} was let in"),
        }
    }
}

#[tokio::test]
async fn large_messages_close_the_connection() {
    let address = new_market().await;
    let mut ann = Browser::open(address).await;
    ann.send_text("x".repeat(2_000)).await;
    ann.closed().await;
}

#[tokio::test]
async fn trades_do_not_reveal_names() {
    let address = new_market().await;
    let mut ann = Browser::joined(address, "Ann").await;
    let mut bob = Browser::joined(address, "Bob").await;
    ann.place("sell", 10_000, 3).await;
    ann.next("placed").await;
    bob.place("buy", 10_000, 3).await;
    bob.next("placed").await;

    let mut watcher = Browser::open(address).await;
    let history = watcher.next("history").await;
    let time = &history["trades"][0]["time"];
    let trades = json!([{"number": 1, "stock": 0, "price": 10_000, "quantity": 3, "time": time}]);
    assert_eq!(history["trades"], trades);
    // The small lines hold only times and prices.
    assert_eq!(history["lines"][0], json!([[time, 10_000]]));
    assert_eq!(history["lines"][1], json!([]));

    // The chart needs no name either.
    watcher.send(json!({"type": "chart", "stock": 0})).await;
    assert_eq!(
        watcher.next("chart").await,
        json!({"type": "chart", "stock": 0, "points": [[time, 10_000]], "trades": trades})
    );
    watcher.send(json!({"type": "chart", "stock": 1})).await;
    assert_eq!(
        watcher.next("chart").await,
        json!({"type": "chart", "stock": 1, "points": [], "trades": []})
    );
    watcher.send(json!({"type": "chart", "stock": 99})).await;
    assert_eq!(
        watcher.next("refused").await["message"],
        "There is no such stock."
    );
}

/// Far more trades than a page can be sent. It gets the newest ones, and its owner's account and the prices end up right.
#[tokio::test]
async fn a_flood_of_trades_does_not_cut_off_a_page() {
    const TRADES: u64 = 100_000;
    let mut market = Market::new(STOCKS.len());
    let ann = market.add_trader("Ann", 0, TRADES).unwrap();
    let engine = start(market);
    let address = serve(engine.clone()).await;
    let mut bob = Browser::joined(address, "Bob").await;
    // The second trader, after Ann.
    let bobs = TraderId(2);

    // Sent without waiting for the answers, which nobody reads. That is as fast as the engine can take them.
    let place = |trader, side, quantity| {
        engine.requests.send(Request::Place {
            trader,
            stock: StockId(0),
            side,
            price: Price(1),
            quantity: Quantity(quantity),
            reply: oneshot::channel().0,
        })
    };
    let trading = async {
        assert!(place(ann, Side::Sell, TRADES as u32).await.is_ok());
        for _ in 0..TRADES {
            assert!(place(bobs, Side::Buy, 1).await.is_ok());
        }
    };
    let watching = async {
        bob.until(|message| message["stocks"][0]["volume"] == TRADES)
            .await
    };
    let (news, ()) = tokio::join!(watching, trading);
    let trades = news["trades"].as_array().unwrap();
    assert_eq!(trades.len(), 50);
    assert_eq!(trades[49]["number"], TRADES);
    bob.sees(|message| message["free_cash"] == 1_000_000 - TRADES)
        .await;
}

/// The last second's trades are repeated, so a page that misses some news still gets them all.
#[tokio::test]
async fn news_repeats_the_last_trades() {
    let address = new_market().await;
    let mut ann = Browser::joined(address, "Ann").await;
    let mut bob = Browser::joined(address, "Bob").await;
    for number in 1..=3 {
        ann.place("sell", 10_000, 1).await;
        ann.next("placed").await;
        bob.place("buy", 10_000, 1).await;
        bob.next("placed").await;
        bob.sees(|message| message["stocks"][0]["volume"] == number)
            .await;
    }
    let news = bob
        .sees(|message| message["stocks"][0]["volume"] == 3)
        .await;
    let numbers: Vec<&Value> = news["trades"]
        .as_array()
        .unwrap()
        .iter()
        .map(|trade| &trade["number"])
        .collect();
    assert_eq!(numbers, [1, 2, 3]);
}

/// Found by `time_web`: every answer took 40 ms, because the system held small messages back to send them together.
#[tokio::test]
async fn answers_are_not_held_back() {
    let address = new_market().await;
    let mut ann = Browser::joined(address, "Ann").await;
    let start = Instant::now();
    for _ in 0..50 {
        ann.place("buy", 1, 1).await;
        ann.next("placed").await;
    }
    // Held back, these take about a second.
    assert!(
        start.elapsed() < Duration::from_millis(500),
        "{:?}",
        start.elapsed()
    );
}

#[tokio::test]
async fn a_full_channel_says_busy() {
    let (engine, mut incoming) = pretend_engine();
    let address = serve(engine.clone()).await;
    let mut ann = Browser::open(address).await;
    let (reply, _unanswered) = asked_for_history(&mut incoming).await;
    reply.send(History::default()).unwrap();
    ann.next("history").await;

    // Nothing reads `incoming` from here. Fill its one place, unless the server already has.
    let (reply, _answer) = oneshot::channel();
    let _ = engine.requests.try_send(Request::Prices { reply });
    ann.send(json!({"type": "join", "name": "Ann"})).await;
    assert_eq!(
        ann.next("refused").await["message"],
        "The market is busy. Try again."
    );
}

/// Without this a page cannot tell a quiet market from a dead connection.
#[tokio::test]
async fn a_quiet_connection_still_hears_something() {
    let mut watcher = Browser::open(new_market().await).await;
    watcher.next("still_here").await;
}

#[tokio::test]
async fn health_answers() {
    let address = new_market().await;
    assert!(get(address, "/health").await.starts_with("HTTP/1.1 200"));

    let (engine, incoming) = pretend_engine();
    drop(incoming);
    let stopped = serve(engine).await;
    assert!(get(stopped, "/health").await.starts_with("HTTP/1.1 503"));
}

#[tokio::test]
async fn the_page_is_served() {
    let address = new_market().await;
    for (path, kind) in [
        ("/", "text/html"),
        ("/app.js", "text/javascript"),
        ("/style.css", "text/css"),
        ("/mukta-400.woff2", "font/woff2"),
        ("/mukta-600.woff2", "font/woff2"),
    ] {
        let answer = get(address, path).await;
        assert!(answer.starts_with("HTTP/1.1 200"), "{path}: {answer}");
        assert!(
            answer.contains(&format!("content-type: {kind}")),
            "{path}: {answer}"
        );
    }
}

#[tokio::test]
async fn anyone_can_start_and_stop_a_stress_test() {
    let address = new_market().await;
    let mut one = Browser::open(address).await;
    let mut two = Browser::open(address).await;
    assert_eq!(one.next("stress").await["traders"], 0);
    one.send(json!({"type": "stress", "traders": 101})).await;
    one.next("refused").await;

    one.send(json!({"type": "stress", "traders": 100})).await;
    let running = two
        .until(|message| message["traders"] == 100 && message["trades"] != 0)
        .await;
    assert!(running["requests"].as_u64() > Some(0));
    let mut late = Browser::open(address).await;
    assert_eq!(late.next("stress").await["traders"], 100);

    two.send(json!({"type": "stress", "traders": 0})).await;
    one.until(|message| message["type"] == "stress" && message["traders"] == 0)
        .await;
}

#[tokio::test]
async fn anyone_can_switch_the_bots() {
    let address = new_market().await;
    let mut one = Browser::open(address).await;
    let mut two = Browser::open(address).await;
    for browser in [&mut one, &mut two] {
        assert_eq!(browser.next("bots").await["on"], false);
    }

    // Neither has joined.
    one.send(json!({"type": "bots", "on": true})).await;
    for browser in [&mut one, &mut two] {
        assert_eq!(browser.next("bots").await["on"], true);
    }
    let mut later = Browser::open(address).await;
    assert_eq!(later.next("bots").await["on"], true, "the first it hears");

    // Pressing it when it is already on is not news. Turning it off is.
    two.send(json!({"type": "bots", "on": true})).await;
    two.send(json!({"type": "bots", "on": false})).await;
    for browser in [&mut one, &mut two, &mut later] {
        assert_eq!(browser.next("bots").await["on"], false);
    }
}

#[tokio::test]
async fn scores_reach_the_page() {
    let (address, scores) = serve_with_bots(start(Market::new(STOCKS.len()))).await;
    let mut ann = Browser::open(address).await;
    assert_eq!(ann.next("bots").await["scores"], json!([]));

    scores.send_replace(vec![Score {
        name: "Heron",
        habit: "Dips",
        worth: 2_399_540,
        ahead: 1_420,
    }]);
    assert_eq!(
        ann.next("bots").await,
        json!({"type": "bots", "on": false, "scores": [
            {"name": "Heron", "habit": "Dips", "worth": 2_399_540, "ahead": 1_420}
        ]})
    );
}

#[tokio::test]
async fn a_visitor_starts_with_a_given_name() {
    let mut visitor = Browser::visit(public_market().await, ANN).await;
    visitor.send(json!({"type": "start"})).await;
    let joined = visitor.next("joined").await;
    let name = joined["name"].as_str().unwrap();
    assert_eq!(name.split(' ').count(), 3, "{name}");
    assert_eq!(joined["secret"].as_str().unwrap().len(), 32);
    assert_eq!(visitor.next("account").await, account(1_000_000, 20));

    visitor.send(json!({"type": "start"})).await;
    assert_eq!(
        visitor.next("refused").await["message"],
        "You have already joined."
    );
}

#[tokio::test]
async fn a_visitor_cannot_use_the_controls() {
    let address = public_market().await;
    let mut visitor = Browser::visit(address, ANN).await;
    for message in [
        json!({"type": "join", "name": "Ann"}),
        json!({"type": "bots", "on": true}),
        json!({"type": "stress", "traders": 100}),
        json!({"type": "stress", "traders": 0}),
    ] {
        visitor.send(message).await;
        visitor.next("refused").await;
    }
    let mut later = Browser::visit(address, ANN).await;
    assert_eq!(later.next("bots").await["on"], false);
    let stress = later.sees(|message| message["type"] == "stress").await;
    assert_eq!(stress["traders"], 0);
}

#[tokio::test]
async fn at_home_people_choose_their_name() {
    let mut ann = Browser::open(new_market().await).await;
    ann.send(json!({"type": "start"})).await;
    assert_eq!(ann.next("refused").await["message"], "Type a name to join.");
}

#[tokio::test]
async fn the_page_knows_its_mode() {
    let home = get(new_market().await, "/").await;
    assert!(home.contains("<html lang=\"en\">"));
    let public = get(public_market().await, "/").await;
    assert!(public.contains("<html lang=\"en\" data-public>"));
}

#[tokio::test]
async fn the_public_copy_has_what_sites_need() {
    let public = public_market().await;
    let home = new_market().await;
    for (path, kind, text) in [
        ("/robots.txt", "text/plain", "Sitemap:"),
        ("/sitemap.xml", "application/xml", "<lastmod>"),
        ("/llms.txt", "text/plain", "# Rust Exchange"),
        ("/llms-full.txt", "text/plain", "Is the money real?"),
        ("/facts.jsonld", "application/ld+json", "FAQPage"),
        ("/preview.png", "image/png", "PNG"),
        ("/icon.svg", "image/svg+xml", "<svg"),
    ] {
        let answer = get(public, path).await;
        assert!(answer.starts_with("HTTP/1.1 200"), "{path}: {answer}");
        assert!(answer.contains(&format!("content-type: {kind}")), "{path}");
        assert!(answer.contains(text), "{path}");
    }
    assert!(get(home, "/robots.txt").await.starts_with("HTTP/1.1 404"));
    assert!(get(public, "/health").await.starts_with("HTTP/1.1 200"));

    let missing = get(public, "/nothing").await;
    assert!(missing.starts_with("HTTP/1.1 404"));
    assert!(missing.contains("There is no such page"));
}

#[tokio::test]
async fn public_answers_carry_safety_headers() {
    let public = public_market().await;
    for path in ["/", "/app.js", "/nothing"] {
        let answer = get(public, path).await;
        for header in [
            "strict-transport-security: max-age=31536000",
            "content-security-policy: default-src 'none';",
            "x-content-type-options: nosniff",
            "referrer-policy: strict-origin-when-cross-origin",
            "x-frame-options: DENY",
        ] {
            assert!(answer.contains(header), "{path} has no {header}");
        }
    }
    // Cloudflare would otherwise keep an old script beside a new page.
    assert!(
        get(public, "/app.js")
            .await
            .contains("cache-control: no-cache")
    );
    let home = get(new_market().await, "/").await;
    assert!(!home.contains("strict-transport-security"));
}

#[tokio::test]
async fn a_visitor_must_come_through_the_tunnel() {
    let address = public_market().await;
    let origin = format!("http://{address}");
    for visitor in [None, Some("somewhere"), Some("")] {
        match connect_as(address, Some(&origin), visitor).await {
            Err(Error::Http(answer)) => assert_eq!(answer.status(), 403, "{visitor:?}"),
            other => panic!("{visitor:?}: {:?}", other.map(|_| "connected")),
        }
    }
    assert!(get(address, "/health").await.starts_with("HTTP/1.1 200"));
}

/// The page matches answers to requests by their order, so a refusal counts as an answer too.
#[tokio::test]
async fn too_many_messages_are_refused_one_by_one() {
    let address = public_market().await;
    let mut ann = Browser::visit(address, ANN).await;
    for _ in 0..31 {
        ann.send(json!({"type": "resume", "secret": "unknown"}))
            .await;
    }
    for _ in 0..30 {
        ann.next("join_again").await;
    }
    assert_eq!(
        ann.next("refused").await["message"],
        "Too fast. Wait a moment and try again."
    );
    // Still connected, and it gets better.
    tokio::time::sleep(Duration::from_millis(300)).await;
    ann.send(json!({"type": "resume", "secret": "unknown"}))
        .await;
    ann.next("join_again").await;
    assert_eq!((ann.count("join_again"), ann.count("refused")), (31, 1));
}

#[tokio::test]
async fn at_home_there_are_no_limits() {
    let mut ann = Browser::open(new_market().await).await;
    for _ in 0..200 {
        ann.send(json!({"type": "chart", "stock": 0})).await;
    }
    for _ in 0..200 {
        ann.next("chart").await;
    }
    assert_eq!(ann.count("refused"), 0);
}

#[tokio::test]
async fn a_visitor_gets_five_accounts() {
    let address = public_market().await;
    let mut secret = Value::Null;
    for _ in 0..5 {
        let mut ann = Browser::visit(address, ANN).await;
        ann.send(json!({"type": "start"})).await;
        secret = ann.next("joined").await["secret"].clone();
    }
    // The server may take a moment to hear that the last page has closed.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut ann = Browser::visit(address, ANN).await;
    ann.send(json!({"type": "start"})).await;
    assert_eq!(
        ann.next("refused").await["message"],
        "Too many new accounts from your connection. Try again later."
    );
    // Going back to an account is not a new one.
    ann.send(json!({"type": "resume", "secret": secret})).await;
    ann.next("joined").await;

    let mut bob = Browser::visit(address, BOB).await;
    bob.send(json!({"type": "start"})).await;
    bob.next("joined").await;
}

#[tokio::test]
async fn a_page_too_many_is_told_so() {
    let address = public_market().await;
    let mut pages = Vec::new();
    for _ in 0..5 {
        let mut page = Browser::visit(address, ANN).await;
        page.next("stocks").await;
        pages.push(page);
    }
    let mut sixth = Browser::visit(address, ANN).await;
    assert_eq!(
        sixth.next("full").await["message"],
        "The market is full. This page tries again every 30 seconds."
    );
    sixth.closed().await;
    assert_eq!(sixth.count("stocks"), 0);
    Browser::visit(address, BOB).await.next("stocks").await;

    pages.pop();
    tokio::time::sleep(Duration::from_millis(100)).await;
    Browser::visit(address, ANN).await.next("stocks").await;
}

#[tokio::test]
async fn a_market_with_a_thousand_people_says_when_to_come_back() {
    let mut market = Market::new(STOCKS.len());
    for number in 0..1_000 {
        market.join(&format!("Person {number}")).unwrap();
    }
    let (address, _scores) = serve_as(start(market), Mode::Public).await;
    let mut ann = Browser::visit(address, ANN).await;
    ann.send(json!({"type": "start"})).await;
    assert_eq!(
        ann.next("refused").await["message"],
        "The market is full for today. You can still watch. A new one opens at 04:00 UK time."
    );
    ann.send(json!({"type": "chart", "stock": 0})).await;
    ann.next("chart").await;
}

/// Each answer to one costs the home's upload, and none of them is a message that the page sends.
#[tokio::test]
async fn a_flood_of_pings_ends_the_connection() {
    let address = public_market().await;
    for frame in [Message::Ping("x".into()), Message::Pong("x".into())] {
        let mut ann = Browser::visit(address, ANN).await;
        ann.next("history").await;
        for _ in 0..1_000 {
            if ann.socket.send(frame.clone()).await.is_err() {
                break;
            }
        }
        ann.closed().await;
    }
    let mut ann = Browser::visit(address, ANN).await;
    ann.socket.send(Message::Binary("x".into())).await.unwrap();
    ann.closed().await;
}

/// Reads whatever comes and never says a word, as the tunnel does for a phone that has gone.
#[tokio::test]
async fn a_page_that_has_gone_is_noticed() {
    let address = public_market().await;
    let mut stream = TcpStream::connect(address).await.unwrap();
    let request = format!(
        "GET /ws HTTP/1.1\r\nHost: {address}\r\nOrigin: http://{address}\r\nCF-Connecting-IP: {ANN}\r\n\
         Connection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\
         Sec-WebSocket-Key: {}\r\n\r\n",
        generate_key()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    // Meanwhile one that answers stays.
    let mut bob = Browser::visit(address, BOB).await;
    let started = Instant::now();
    let mut everything = Vec::new();
    let gone = stream.read_to_end(&mut everything);
    let stays = async {
        loop {
            bob.next("still_here").await;
        }
    };
    tokio::select! {
        ended = tokio::time::timeout(Duration::from_secs(16), gone) => {
            ended.expect("the server gives up on it").unwrap();
        }
        () = stays => {}
    }
    assert!(started.elapsed() > Duration::from_secs(9), "not too soon");
    assert!(everything.starts_with(b"HTTP/1.1 101"));
    bob.next("still_here").await;
}

#[tokio::test]
async fn a_flood_of_charts_is_refused() {
    let mut ann = Browser::visit(public_market().await, ANN).await;
    for _ in 0..15 {
        ann.send(json!({"type": "chart", "stock": 0})).await;
    }
    for _ in 0..5 {
        ann.next("refused").await;
    }
    assert_eq!(ann.count("chart"), 10);
}

#[tokio::test]
async fn a_flood_of_files_is_refused() {
    let address = public_market().await;
    let mut codes = Vec::new();
    for _ in 0..70 {
        let mut stream = TcpStream::connect(address).await.unwrap();
        let request = format!(
            "GET /icon.svg HTTP/1.1\r\nHost: {address}\r\nCF-Connecting-IP: {ANN}\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        codes.push(answer[9..12].to_string());
    }
    assert!(codes[..60].iter().all(|code| code == "200"));
    assert!(codes[60..].iter().any(|code| code == "429"));
    assert!(get(address, "/health").await.starts_with("HTTP/1.1 200"));
}

/// Cloudflare can keep what never changes, so that it does not come from home each time.
#[tokio::test]
async fn large_files_can_be_kept() {
    let public = public_market().await;
    for path in [
        "/mukta-400.woff2",
        "/mukta-600.woff2",
        "/preview.png",
        "/icon.svg",
    ] {
        let answer = get(public, path).await;
        assert!(
            answer.contains("cache-control: public, max-age=86400"),
            "{path}"
        );
    }
}

/// Someone with hundreds of waiting orders has a large account, and it is sent with each change.
#[test]
fn a_large_account_is_sent_less_often() {
    let ms = Duration::from_millis;
    assert_eq!(account_rest(Mode::Home, 1_000), ms(100));
    assert_eq!(account_rest(Mode::Public, 1_000), ms(250));
    assert_eq!(account_rest(Mode::Public, 20_000), ms(1_000));
}

/// Cloudflare and browsers may keep these for hours, so a changed file needs a new address.
#[tokio::test]
async fn the_script_and_style_have_their_version_in_the_address() {
    for address in [new_market().await, public_market().await] {
        let page = get(address, "/").await;
        for name in ["/app.js?v=", "/style.css?v="] {
            let start = page.find(name).unwrap_or_else(|| panic!("no {name}"));
            let path = page[start..].split('"').next().unwrap();
            assert_eq!(path.len(), name.len() + 16, "{path}");
            assert!(get(address, path).await.starts_with("HTTP/1.1 200"));
        }
    }
}
