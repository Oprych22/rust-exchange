//! The web server: the page's files, a health check, and one WebSocket for each open page.
//!
//! Everything here is async: a connection that is waiting gives its thread back, so a few threads serve everyone.
//! Nothing here touches the market. It sends the engine thread requests and passes on the answers.

use std::collections::{HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::ws::{Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::extract::{self, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::middleware::{Next, from_fn};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::serve::ListenerExt;
use exchange::generator::Random;
use exchange::types::{OrderId, Price, Quantity, Refusal, StockId, TraderId};
use tokio::net::TcpListener;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{oneshot, watch};
use tokio::time::{Instant, MissedTickBehavior};

use crate::bots::{self, Score};
use crate::crowd::{self, SIZES};
use crate::engine::{Engine, Reply, Request};
use crate::messages::{FromBrowser, ScoreLine, StockLine, ToBrowser};
use crate::names::made_up;
use crate::stocks::STOCKS;
use crate::visitors::{Place, Visitors};

const LARGEST_MESSAGE: usize = 1_024;
/// The page gives up on a connection after 10 seconds without a word (`SILENCE` in app.js).
const HEARTBEAT: Duration = Duration::from_secs(3);
const LONGEST_SEND: Duration = Duration::from_secs(5);
const TOO_FAST_PAUSE: Duration = Duration::from_millis(100);
/// A connection that has not said a word for this long has gone. Browsers answer every ping by themselves.
const LONGEST_SILENCE: Duration = Duration::from_secs(10);
/// Pings and pongs between two heartbeats. A page sends one pong.
const MOST_PINGS: usize = 20;
/// Bytes a second that one page's accounts may take on the public copy.
const ACCOUNT_BYTES: f64 = 20_000.0;

/// Most names tried for one visitor. Even with a full market nearly every first try is free.
const NAME_TRIES: usize = 10;

/// Which copy of the market this is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    /// On the home network: people choose their names, and anyone may use the bots' switch and the stress test.
    Home,
    /// Open to strangers: names are given and the controls are refused.
    Public,
}

impl Mode {
    /// How often pages hear news. Strangers' pages share the home's upload, and news is most of it.
    fn news_interval(self) -> Duration {
        match self {
            Mode::Home => Duration::from_millis(100),
            Mode::Public => Duration::from_millis(500),
        }
    }

    /// Each piece of news repeats the trades of this many before it, so a slow page can miss some and still get every
    /// trade.
    fn news_repeated(self) -> usize {
        match self {
            Mode::Home => 10,
            Mode::Public => 2,
        }
    }
}

/// How long to wait after sending someone's account of this many bytes. On the public copy a large one waits longer.
pub fn account_rest(mode: Mode, bytes: usize) -> Duration {
    match mode {
        Mode::Home => Duration::from_millis(100),
        // It goes to one page, so it can be quicker than the news.
        Mode::Public => {
            Duration::from_secs_f64(bytes as f64 / ACCOUNT_BYTES).max(Duration::from_millis(250))
        }
    }
}

/// On every public answer. The page may only load and reach this server, and no other site may show it in a frame.
const PUBLIC_HEADERS: [(HeaderName, &str); 5] = [
    (header::STRICT_TRANSPORT_SECURITY, "max-age=31536000"),
    (
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; img-src 'self'; \
         connect-src 'self' wss://exchange.bromputers.co.uk; base-uri 'none'; form-action 'self'; \
         frame-ancestors 'none'",
    ),
    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (header::REFERRER_POLICY, "strict-origin-when-cross-origin"),
    (header::X_FRAME_OPTIONS, "DENY"),
];
const LASTING_FILES: [&str; 4] = [
    "/mukta-400.woff2",
    "/mukta-600.woff2",
    "/preview.png",
    "/icon.svg",
];

/// What every connection shares. Cloning it copies the ways to reach things, not the things.
#[derive(Clone)]
struct Shared {
    engine: Engine,
    bots: bots::Controls,
    crowd: crowd::Controls,
    mode: Mode,
    /// Nobody at home is counted.
    visitors: Visitors,
    /// The newest news, as the text that every page gets. Empty until the engine has first answered. Only the newest is
    /// kept, so a slow page skips some instead of falling behind.
    news: watch::Receiver<Utf8Bytes>,
    /// Whose account each secret opens. The lock is only ever held for one lookup, never across an `await`.
    secrets: Arc<Mutex<HashMap<String, TraderId>>>,
}

/// Serves the market on this listener until something goes wrong.
pub async fn serve(
    listener: TcpListener,
    engine: Engine,
    bots: bots::Controls,
    crowd: crowd::Controls,
    mode: Mode,
) -> std::io::Result<()> {
    // Send every message at once. Otherwise the system holds small ones back for up to 40 ms to send them together.
    let listener = listener.tap_io(|connection| {
        // A failure only means that it stays slower.
        let _ = connection.set_nodelay(true);
    });
    axum::serve(listener, app(engine, bots, crowd, mode)).await
}

/// Must be called inside a Tokio runtime, because it starts the task that gathers news.
fn app(engine: Engine, bots: bots::Controls, crowd: crowd::Controls, mode: Mode) -> Router {
    let (newest, news) = watch::channel(Utf8Bytes::default());
    tokio::spawn(gather_news(engine.clone(), newest, mode));

    let visitors = Visitors::new();
    let page = Bytes::from(page(mode));
    let router = Router::new()
        .route("/", get(async move || Html(page.clone())))
        .route(
            "/app.js",
            get(async || file("text/javascript", include_str!("../page/app.js"))),
        )
        .route(
            "/style.css",
            get(async || file("text/css", include_str!("../page/style.css"))),
        )
        .route(
            "/mukta-400.woff2",
            get(async || file("font/woff2", include_bytes!("../page/mukta-400.woff2"))),
        )
        .route(
            "/mukta-600.woff2",
            get(async || file("font/woff2", include_bytes!("../page/mukta-600.woff2"))),
        )
        .route("/health", get(health))
        .route("/ws", get(connect));
    let router = match mode {
        Mode::Home => router,
        Mode::Public => with_public_side(router, visitors.clone()),
    };
    router.with_state(Shared {
        engine,
        bots,
        crowd,
        mode,
        visitors,
        news,
        secrets: Arc::default(),
    })
}

/// The page finds out from its first line which copy it is, so nothing has to appear or disappear once it has connected.
fn page(mode: Mode) -> String {
    let mut page = include_str!("../page/index.html").to_string();
    for (path, contents) in [
        ("/app.js", include_str!("../page/app.js")),
        ("/style.css", include_str!("../page/style.css")),
    ] {
        // Cloudflare and browsers may keep these for hours, so a changed file gets a new address.
        let mut version = DefaultHasher::new();
        contents.hash(&mut version);
        let wanted = format!("\"{path}?v={:016x}\"", version.finish());
        page = page.replacen(&format!("\"{path}\""), &wanted, 1);
    }
    if mode == Mode::Home {
        return page;
    }
    let head = format!(
        "{}<script type=\"application/ld+json\">\n{}</script>\n",
        include_str!("../page/public/head.html"),
        include_str!("../page/public/facts.jsonld"),
    );
    for (home, public) in [
        ("<html lang=\"en\">", "<html lang=\"en\" data-public>"),
        (
            "<title>Rust Exchange</title>\n<link rel=\"icon\" href=\"data:,\">\n",
            &head,
        ),
    ] {
        assert!(page.contains(home), "the page has {home}");
        page = page.replacen(home, public, 1);
    }
    page
}

/// What search engines, link previews and browsers ask a public site for.
fn with_public_side(router: Router<Shared>, visitors: Visitors) -> Router<Shared> {
    const TEXT: &str = "text/plain; charset=utf-8";
    let text = |kind, contents: &'static str| get(async move || file(kind, contents));
    router
        .route(
            "/robots.txt",
            text(TEXT, include_str!("../page/public/robots.txt")),
        )
        .route(
            "/llms.txt",
            text(TEXT, include_str!("../page/public/llms.txt")),
        )
        .route(
            "/llms-full.txt",
            text(TEXT, include_str!("../page/public/llms-full.txt")),
        )
        .route(
            "/sitemap.xml",
            text(
                "application/xml",
                include_str!("../page/public/sitemap.xml"),
            ),
        )
        .route(
            "/facts.jsonld",
            text(
                "application/ld+json",
                include_str!("../page/public/facts.jsonld"),
            ),
        )
        .route(
            "/icon.svg",
            text("image/svg+xml", include_str!("../page/public/icon.svg")),
        )
        .route(
            "/preview.png",
            get(async || file("image/png", include_bytes!("../page/public/preview.png"))),
        )
        .fallback(async || {
            (
                StatusCode::NOT_FOUND,
                Html(include_str!("../page/public/missing.html")),
            )
        })
        .layer(from_fn(move |request: extract::Request, next: Next| {
            let visitors = visitors.clone();
            async move {
                let path = request.uri().path();
                // Connections have limits of their own. Only this machine can leave out the address.
                let visitor = visitor_address(request.headers())
                    .filter(|_| path != "/ws" && path != "/health");
                let lasting = LASTING_FILES.contains(&path);
                let allowed = visitor.is_none_or(|visitor| visitors.may_load(visitor, now()));
                let mut answer = if allowed {
                    next.run(request).await
                } else {
                    StatusCode::TOO_MANY_REQUESTS.into_response()
                };
                let headers = answer.headers_mut();
                for (name, value) in PUBLIC_HEADERS {
                    headers.insert(name, HeaderValue::from_static(value));
                }
                // Cloudflare and browsers may keep these. Anything else has to fit the newest page.
                let keep = if allowed && lasting {
                    "public, max-age=86400"
                } else {
                    "no-cache"
                };
                headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(keep));
                answer
            }
        }))
}

fn file(kind: &'static str, contents: impl IntoResponse) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, kind)], contents)
}

async fn health(State(shared): State<Shared>) -> (StatusCode, &'static str) {
    if shared.engine.requests.is_closed() {
        (StatusCode::SERVICE_UNAVAILABLE, "engine stopped")
    } else {
        (StatusCode::OK, "ok")
    }
}

/// Asks for news several times a second and writes it down once for everyone. So another open page makes no work for the
/// engine, and here only the sending.
async fn gather_news(engine: Engine, newest: watch::Sender<Utf8Bytes>, mode: Mode) {
    let mut ticks = tokio::time::interval(mode.news_interval());
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    // The number of the last trade at each of the last few ticks.
    let mut told = VecDeque::from([0]);
    let mut prices = Vec::new();

    // Closed means the server itself has gone.
    while !newest.is_closed() {
        ticks.tick().await;
        let after = told[0];
        let Some(news) = engine.ask(|reply| Request::News { after, reply }).await else {
            return;
        };
        told.push_back(news.last_trade);
        if told.len() > mode.news_repeated() {
            told.pop_front();
        }
        // A trade always changes a price's figures too: the volume.
        if news.prices != prices {
            newest.send_replace(text(&ToBrowser::from(&news)));
            prices = news.prices;
        }
    }
}

fn text(message: &ToBrowser) -> Utf8Bytes {
    serde_json::to_string(message)
        .expect("our own messages always turn into JSON")
        .into()
}

async fn connect(
    State(shared): State<Shared>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    if !from_our_page(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let upgrade = upgrade
        .max_message_size(LARGEST_MESSAGE)
        .max_frame_size(LARGEST_MESSAGE);
    let place = match shared.mode {
        Mode::Home => None,
        Mode::Public => {
            let Some(address) = visitor_address(&headers) else {
                return StatusCode::FORBIDDEN.into_response();
            };
            match shared.visitors.enter(address, now()) {
                Some(place) => Some(place),
                // A page cannot see why a connection was refused, so this one is accepted to say it.
                None => return upgrade.on_upgrade(say_full),
            }
        }
    };
    upgrade.on_upgrade(async |socket| {
        let connection = Connection {
            socket,
            shared,
            place,
            trader: None,
            account: None,
        };
        // Both endings are normal: the browser went away, or it has to reconnect.
        let _ = connection.run().await;
    })
}

async fn say_full(mut socket: WebSocket) {
    let message = "The market is full. This page tries again every 30 seconds.";
    let full = Message::Text(text(&ToBrowser::Full { message }));
    // It is over either way.
    let _ = tokio::time::timeout(LONGEST_SEND, async {
        socket.send(full).await?;
        socket.send(Message::Close(None)).await
    })
    .await;
}

/// Cloudflare puts this on every request, in place of whatever the visitor sent.
fn visitor_address(headers: &HeaderMap) -> Option<IpAddr> {
    headers.get("CF-Connecting-IP")?.to_str().ok()?.parse().ok()
}

/// The limits use the standard clock, which Tokio's own is built on.
fn now() -> std::time::Instant {
    std::time::Instant::now()
}

/// Browsers let any site open a WebSocket to any other, but always say which site is asking. It must be the address
/// this request came to.
fn from_our_page(headers: &HeaderMap) -> bool {
    let text = |name| headers.get(name).and_then(|value| value.to_str().ok());
    let (Some(origin), Some(host)) = (text(header::ORIGIN), text(header::HOST)) else {
        return false;
    };
    origin
        .split_once("://")
        .is_some_and(|(_, site)| site == host)
}

/// The connection is over. Returned as an error so that `?` can end it from anywhere.
struct Closed;

/// Why the market did not do what someone asked.
enum No {
    Busy,
    Refused(Refusal),
}

impl From<No> for ToBrowser {
    fn from(no: No) -> Self {
        match no {
            No::Busy => Self::refused("The market is busy. Try again."),
            No::Refused(refusal) => refusal.into(),
        }
    }
}

/// One open page.
struct Connection {
    socket: WebSocket,
    shared: Shared,
    /// `None` at home, where nothing is limited.
    place: Option<Place>,
    /// `None` while only watching.
    trader: Option<TraderId>,
    /// Changes when that trader's account does.
    account: Option<watch::Receiver<()>>,
}

impl Connection {
    async fn run(mut self) -> Result<(), Closed> {
        let mut news = self.shared.news.clone();
        let mut account_due = Instant::now();
        let (mut heard, mut pings) = (Instant::now(), 0);
        let mut switch = self.shared.bots.on.subscribe();
        let mut scores = self.shared.bots.scores.clone();
        let mut crowd = self.shared.crowd.report.clone();
        crowd.mark_changed();
        let mut heartbeat = tokio::time::interval(HEARTBEAT);
        heartbeat.set_missed_tick_behavior(MissedTickBehavior::Delay);

        self.send(ToBrowser::Stocks {
            stocks: STOCKS.iter().map(StockLine::from).collect(),
        })
        .await?;
        let history = self.ask(|reply| Request::History { reply }).await?;
        self.send(ToBrowser::from(&history)).await?;
        switch.mark_changed();
        // It may be older than the history, but any change since then is on its way.
        news.mark_changed();

        loop {
            // Waits for whichever comes first and drops the other waits. C#: `Task.WhenAny`, with the rest cancelled.
            tokio::select! {
                _ = heartbeat.tick() => {
                    // The network may keep accepting messages for a page that has gone, so one has to answer.
                    if heard.elapsed() > LONGEST_SILENCE {
                        return Err(Closed);
                    }
                    pings = 0;
                    self.send(ToBrowser::StillHere).await?;
                    self.send_message(Message::Ping(Bytes::new())).await?;
                }
                changed = news.changed() => {
                    changed.map_err(|_| Closed)?;
                    // A separate step, because the borrow holds a lock that must not be kept while sending. Cloning copies
                    // a pointer, not the text.
                    let newest = news.borrow_and_update().clone();
                    if !newest.is_empty() {
                        self.send_text(newest).await?;
                    }
                }
                Ok(()) = changed_after(&mut self.account, account_due) => {
                    let bytes = self.send_account().await?;
                    account_due = Instant::now() + account_rest(self.shared.mode, bytes);
                }
                // `Ok` only matches while the other end is there, so a page works on without the bots.
                Ok(()) = switch.changed() => self.send_bots(&mut switch, &mut scores).await?,
                Ok(()) = scores.changed() => self.send_bots(&mut switch, &mut scores).await?,
                Ok(()) = crowd.changed() => {
                    let report = ToBrowser::from(&*crowd.borrow_and_update());
                    self.send(report).await?;
                }
                message = self.socket.recv() => {
                    heard = Instant::now();
                    match message {
                        Some(Ok(Message::Text(text))) => self.handle(&text).await?,
                        // Each ping is answered, so a flood of them would use the upload.
                        Some(Ok(Message::Ping(_) | Message::Pong(_))) if pings < MOST_PINGS => pings += 1,
                        Some(_) | None => return Err(Closed),
                    }
                }
            }
        }
    }

    async fn handle(&mut self, text: &str) -> Result<(), Closed> {
        // Before reading it, which is work too.
        if self
            .place
            .as_ref()
            .is_some_and(|place| !place.may_send(now()))
        {
            // Hearing no more from them meanwhile keeps the answers to a flood few.
            tokio::time::sleep(TOO_FAST_PAUSE).await;
            let message = "Too fast. Wait a moment and try again.";
            return self.send(ToBrowser::refused(message)).await;
        }
        let Ok(message) = serde_json::from_str(text) else {
            return self
                .send(ToBrowser::refused(
                    "The market could not read that request.",
                ))
                .await;
        };

        // Hiding these on the page is not enough: anyone can send any message.
        if self.shared.mode == Mode::Public
            && matches!(
                message,
                FromBrowser::Join { .. } | FromBrowser::Bots { .. } | FromBrowser::Stress { .. }
            )
        {
            let message = "That is not possible on the public market.";
            return self.send(ToBrowser::refused(message)).await;
        }

        match (message, self.trader) {
            (
                FromBrowser::Join { .. } | FromBrowser::Start | FromBrowser::Resume { .. },
                Some(_),
            ) => {
                self.send(ToBrowser::refused("You have already joined."))
                    .await
            }
            (FromBrowser::Join { name }, None) => {
                let answer = self.request(|reply| Request::Join { name, reply }).await?;
                match answer {
                    Some(trader) => self.joined(trader).await,
                    None => Ok(()),
                }
            }
            (FromBrowser::Start, None) if self.shared.mode == Mode::Home => {
                self.send(ToBrowser::refused("Type a name to join.")).await
            }
            (FromBrowser::Start, None)
                if let Some(Err(why)) = self.place.as_ref().map(|place| place.may_join(now())) =>
            {
                self.send(ToBrowser::refused(why)).await
            }
            (FromBrowser::Start, None) => match self.join_with_any_name().await? {
                Ok(trader) => self.joined(trader).await,
                Err(No::Refused(Refusal::MarketFull)) => {
                    let message = "The market is full for today. You can still watch. \
                                   A new one opens at 04:00 UK time.";
                    self.send(ToBrowser::refused(message)).await
                }
                Err(no) => self.send(no.into()).await,
            },
            (FromBrowser::Resume { secret }, None) => {
                let known = self.secrets().get(&secret).copied();
                match known {
                    Some(trader) => self.welcome(trader, secret).await,
                    None => self.send(ToBrowser::JoinAgain).await,
                }
            }
            (FromBrowser::Bots { on }, _) => {
                // Only a real change wakes the bots and the other pages.
                self.shared.bots.on.send_if_modified(|now| {
                    let changed = *now != on;
                    *now = on;
                    changed
                });
                Ok(())
            }
            (FromBrowser::Stress { traders }, _) => {
                if traders != 0 && !SIZES.contains(&traders) {
                    let message = "A stress test has 100, 1,000 or 10,000 traders.";
                    return self.send(ToBrowser::refused(message)).await;
                }
                self.shared.crowd.size.send_replace(traders);
                Ok(())
            }
            // The page asks again by itself after a second.
            (FromBrowser::Chart { .. }, _)
                if self
                    .place
                    .as_ref()
                    .is_some_and(|place| !place.may_have_chart(now())) =>
            {
                self.send(ToBrowser::refused("Too many charts. Wait a moment."))
                    .await
            }
            (FromBrowser::Chart { stock }, _) => {
                let chart = self
                    .request(|reply| Request::Chart {
                        stock: StockId(stock),
                        reply,
                    })
                    .await?;
                match chart {
                    Some(chart) => self.send(ToBrowser::chart(stock, &chart)).await,
                    None => Ok(()),
                }
            }
            (FromBrowser::Place { .. } | FromBrowser::Cancel { .. }, None) => {
                self.send(ToBrowser::refused("Join the market first."))
                    .await
            }
            (
                FromBrowser::Place {
                    stock,
                    side,
                    price,
                    quantity,
                },
                Some(trader),
            ) => {
                let placed = self
                    .request(|reply| Request::Place {
                        trader,
                        stock: StockId(stock),
                        side: side.into(),
                        price: Price(price),
                        quantity: Quantity(quantity),
                        reply,
                    })
                    .await?;
                match placed {
                    Some(placed) => {
                        self.send(ToBrowser::Placed {
                            order: placed.order.0,
                        })
                        .await
                    }
                    None => Ok(()),
                }
            }
            (FromBrowser::Cancel { order }, Some(trader)) => {
                let cancelled = self
                    .request(|reply| Request::Cancel {
                        trader,
                        order: OrderId(order),
                        reply,
                    })
                    .await?;
                match cancelled {
                    Some(_) => self.send(ToBrowser::Cancelled { order }).await,
                    None => Ok(()),
                }
            }
        }
    }

    /// Sends the engine what a person asked for. If the answer is no, tells them why and returns `None`.
    async fn request<T>(
        &mut self,
        request: impl FnOnce(Reply<Result<T, Refusal>>) -> Request,
    ) -> Result<Option<T>, Closed> {
        match self.try_request(request).await? {
            Ok(answer) => Ok(Some(answer)),
            Err(no) => {
                self.send(no.into()).await?;
                Ok(None)
            }
        }
    }

    /// The same without telling them. Never waits for space: a busy market says so at once, rather than letting orders
    /// pile up.
    async fn try_request<T>(
        &mut self,
        request: impl FnOnce(Reply<Result<T, Refusal>>) -> Request,
    ) -> Result<Result<T, No>, Closed> {
        let (reply, answer) = oneshot::channel();
        match self.shared.engine.requests.try_send(request(reply)) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => return Ok(Err(No::Busy)),
            Err(TrySendError::Closed(_)) => return Err(Closed),
        }
        Ok(answer.await.map_err(|_| Closed)?.map_err(No::Refused))
    }

    /// Joins with the first made-up name that is free.
    async fn join_with_any_name(&mut self) -> Result<Result<TraderId, No>, Closed> {
        let mut random = Random::new(random_number());
        for _ in 0..NAME_TRIES {
            let name = made_up(&mut random);
            match self
                .try_request(|reply| Request::Join { name, reply })
                .await?
            {
                Err(No::Refused(Refusal::NameTaken)) => {}
                answer => return Ok(answer),
            }
        }
        Ok(Err(No::Busy))
    }

    /// Gives a new account its secret.
    async fn joined(&mut self, trader: TraderId) -> Result<(), Closed> {
        let secret = new_secret();
        self.secrets().insert(secret.clone(), trader);
        self.welcome(trader, secret).await
    }

    /// Ties this connection to an account and sends the page everything about it.
    async fn welcome(&mut self, trader: TraderId, secret: String) -> Result<(), Closed> {
        self.trader = Some(trader);
        // Before looking at the account, so that no change is missed in between.
        self.account = Some(self.ask(|reply| Request::Watch { trader, reply }).await?);
        let view = self
            .ask(|reply| Request::View { trader, reply })
            .await?
            .ok_or(Closed)?;
        let account = ToBrowser::from(&view);
        self.send(ToBrowser::Joined {
            name: view.name,
            secret,
        })
        .await?;
        self.send(account).await
    }

    /// Returns its size in bytes.
    async fn send_account(&mut self) -> Result<usize, Closed> {
        let Some(trader) = self.trader else {
            return Ok(0);
        };
        let view = self
            .ask(|reply| Request::View { trader, reply })
            .await?
            .ok_or(Closed)?;
        let account = text(&ToBrowser::from(&view));
        let bytes = account.len();
        self.send_text(account).await?;
        Ok(bytes)
    }

    /// Marks both as seen, because the message has both.
    async fn send_bots(
        &mut self,
        switch: &mut watch::Receiver<bool>,
        scores: &mut watch::Receiver<Vec<Score>>,
    ) -> Result<(), Closed> {
        let message = ToBrowser::Bots {
            on: *switch.borrow_and_update(),
            scores: scores
                .borrow_and_update()
                .iter()
                .map(ScoreLine::from)
                .collect(),
        };
        self.send(message).await
    }

    /// `&mut` although it changes nothing: a shared `&` may not be kept across an `await` here, because a socket cannot
    /// be used from two threads at once.
    async fn ask<T>(&mut self, request: impl FnOnce(Reply<T>) -> Request) -> Result<T, Closed> {
        self.shared.engine.ask(request).await.ok_or(Closed)
    }

    fn secrets(&self) -> std::sync::MutexGuard<'_, HashMap<String, TraderId>> {
        self.shared
            .secrets
            .lock()
            .expect("nothing panics while holding the secrets")
    }

    async fn send(&mut self, message: ToBrowser) -> Result<(), Closed> {
        self.send_text(text(&message)).await
    }

    async fn send_text(&mut self, text: Utf8Bytes) -> Result<(), Closed> {
        self.send_message(Message::Text(text)).await
    }

    /// A browser that takes too long to accept a message is treated as gone.
    async fn send_message(&mut self, message: Message) -> Result<(), Closed> {
        let sending = self.socket.send(message);
        match tokio::time::timeout(LONGEST_SEND, sending).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) | Err(_) => Err(Closed),
        }
    }
}

/// Waits for the next change, but not before `due`. Changes in between count as one. Waits for ever if there is no account.
async fn changed_after(
    account: &mut Option<watch::Receiver<()>>,
    due: Instant,
) -> Result<(), watch::error::RecvError> {
    match account {
        Some(account) => {
            tokio::time::sleep_until(due).await;
            account.changed().await
        }
        None => std::future::pending().await,
    }
}

/// 16 random bytes from the operating system, written as 32 hex digits. Whoever has it has the account.
fn new_secret() -> String {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).expect("the system can give random bytes");
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// From the operating system, so nobody can work out the next one.
fn random_number() -> u64 {
    let mut bytes = [0; 8];
    getrandom::fill(&mut bytes).expect("the system can give random bytes");
    u64::from_le_bytes(bytes)
}
