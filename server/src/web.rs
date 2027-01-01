//! The web server: the page's files, a health check, and one WebSocket for each open page.
//!
//! Everything here is async: a connection that is waiting gives its thread back, so a few threads serve everyone.
//! Nothing here touches the market. It sends the engine thread requests and passes on the answers.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::extract::ws::{Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::serve::ListenerExt;
use exchange::types::{OrderId, Price, Quantity, Refusal, StockId, TraderId};
use tokio::net::TcpListener;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{oneshot, watch};
use tokio::time::{Instant, MissedTickBehavior};

use crate::bots::{self, Score};
use crate::crowd::{self, SIZES};
use crate::engine::{Engine, Reply, Request};
use crate::messages::{FromBrowser, ScoreLine, StockLine, ToBrowser};
use crate::stocks::STOCKS;

const LARGEST_MESSAGE: usize = 1_024;
/// How often pages hear news, and how often someone's own account is sent at most.
const NEWS_INTERVAL: Duration = Duration::from_millis(100);
/// Each piece of news repeats the trades of this many before it, so a slow page can miss some and still get every trade.
const NEWS_REPEATED: usize = 10;
/// The page gives up on a connection after 10 seconds without a word (`SILENCE` in app.js).
const HEARTBEAT: Duration = Duration::from_secs(3);
const LONGEST_SEND: Duration = Duration::from_secs(5);

/// What every connection shares. Cloning it copies the ways to reach things, not the things.
#[derive(Clone)]
struct Shared {
    engine: Engine,
    bots: bots::Controls,
    crowd: crowd::Controls,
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
) -> std::io::Result<()> {
    // Send every message at once. Otherwise the system holds small ones back for up to 40 ms to send them together.
    let listener = listener.tap_io(|connection| {
        // A failure only means that it stays slower.
        let _ = connection.set_nodelay(true);
    });
    axum::serve(listener, app(engine, bots, crowd)).await
}

/// Must be called inside a Tokio runtime, because it starts the task that gathers news.
fn app(engine: Engine, bots: bots::Controls, crowd: crowd::Controls) -> Router {
    let (newest, news) = watch::channel(Utf8Bytes::default());
    tokio::spawn(gather_news(engine.clone(), newest));

    Router::new()
        .route("/", get(async || Html(include_str!("../page/index.html"))))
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
        .route("/ws", get(connect))
        .with_state(Shared {
            engine,
            bots,
            crowd,
            news,
            secrets: Arc::default(),
        })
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

/// Asks for news ten times a second and writes it down once for everyone. So another open page makes no work for the
/// engine, and here only the sending.
async fn gather_news(engine: Engine, newest: watch::Sender<Utf8Bytes>) {
    let mut ticks = tokio::time::interval(NEWS_INTERVAL);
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
        if told.len() > NEWS_REPEATED {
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
    upgrade
        .max_message_size(LARGEST_MESSAGE)
        .max_frame_size(LARGEST_MESSAGE)
        .on_upgrade(async |socket| {
            let connection = Connection {
                socket,
                shared,
                trader: None,
                account: None,
            };
            // Both endings are normal: the browser went away, or it has to reconnect.
            let _ = connection.run().await;
        })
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

/// One open page.
struct Connection {
    socket: WebSocket,
    shared: Shared,
    /// `None` while only watching.
    trader: Option<TraderId>,
    /// Changes when that trader's account does.
    account: Option<watch::Receiver<()>>,
}

impl Connection {
    async fn run(mut self) -> Result<(), Closed> {
        let mut news = self.shared.news.clone();
        let mut account_due = Instant::now();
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
                _ = heartbeat.tick() => self.send(ToBrowser::StillHere).await?,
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
                    self.send_account().await?;
                    account_due = Instant::now() + NEWS_INTERVAL;
                }
                // `Ok` only matches while the other end is there, so a page works on without the bots.
                Ok(()) = switch.changed() => self.send_bots(&mut switch, &mut scores).await?,
                Ok(()) = scores.changed() => self.send_bots(&mut switch, &mut scores).await?,
                Ok(()) = crowd.changed() => {
                    let report = ToBrowser::from(&*crowd.borrow_and_update());
                    self.send(report).await?;
                }
                message = self.socket.recv() => match message {
                    Some(Ok(Message::Text(text))) => self.handle(&text).await?,
                    Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(Closed),
                    Some(Ok(_)) => {}
                },
            }
        }
    }

    async fn handle(&mut self, text: &str) -> Result<(), Closed> {
        let Ok(message) = serde_json::from_str(text) else {
            return self
                .send(ToBrowser::refused(
                    "The market could not read that request.",
                ))
                .await;
        };

        match (message, self.trader) {
            (FromBrowser::Join { .. } | FromBrowser::Resume { .. }, Some(_)) => {
                self.send(ToBrowser::refused("You have already joined."))
                    .await
            }
            (FromBrowser::Join { name }, None) => {
                let answer = self.request(|reply| Request::Join { name, reply }).await?;
                let Some(trader) = answer else {
                    return Ok(());
                };
                let secret = new_secret();
                self.secrets().insert(secret.clone(), trader);
                self.welcome(trader, secret).await
            }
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
        let (reply, answer) = oneshot::channel();
        // Never waits for space: a busy market says so at once, rather than letting orders pile up.
        match self.shared.engine.requests.try_send(request(reply)) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                self.send(ToBrowser::refused("The market is busy. Try again."))
                    .await?;
                return Ok(None);
            }
            Err(TrySendError::Closed(_)) => return Err(Closed),
        }
        match answer.await.map_err(|_| Closed)? {
            Ok(answer) => Ok(Some(answer)),
            Err(refusal) => {
                self.send(refusal.into()).await?;
                Ok(None)
            }
        }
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

    async fn send_account(&mut self) -> Result<(), Closed> {
        let Some(trader) = self.trader else {
            return Ok(());
        };
        let view = self
            .ask(|reply| Request::View { trader, reply })
            .await?
            .ok_or(Closed)?;
        self.send(ToBrowser::from(&view)).await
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

    /// A browser that takes too long to accept a message is treated as gone.
    async fn send_text(&mut self, text: Utf8Bytes) -> Result<(), Closed> {
        let sending = self.socket.send(Message::Text(text));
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
