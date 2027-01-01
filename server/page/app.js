// The page. It keeps no truth of its own: it shows what the server last said and sends what you ask for.
// Prices and cash are whole pence everywhere except on screen.
"use strict";

const LEVELS_IN_BOOK = 10;
const POINTS_KEPT = 3600;
const RECENT_KEPT = 50;
const RETRY_SECONDS = [1, 2, 4, 5];
// The server says something at least every 3 seconds. After this many milliseconds of silence it has gone.
const SILENCE = 10000;
// Only when there are too many pages open: see `full`.
const FULL_RETRY_SECONDS = 30;
const LOST = "Connection lost. These prices are old. Trying again…";
const SECRET = "market-secret";

// Which copy this is. The server says so on the page's first line.
const PUBLIC = "public" in document.documentElement.dataset;
const TITLE = document.title;
const BEST_BOTS = 5;

const $ = (id) => document.getElementById(id);

// ---- What the server has told us ----

let socket = null;
let failures = 0;
let full = false; // the server had no place for this page
let lastHeard = 0;
let stocks = []; // {code, name, opening}
let books = []; // {buys, sells, last, high, low, volume}, in the same order
let recent = []; // the latest trades in any stock, oldest first
let firstNews = true; // since the history arrived
let bots = null; // {on, scores: [{name, habit, worth, ahead}]}, best first
let stress = null; // {traders, seconds_left, requests, trades, typical, slow, line}, once the server has said
let myName = null;
let account = null;
let chart = null; // {stock, trades}, once the open stock's trades have arrived
let open = null; // which stock's page is open
let minutes = 5; // shown on the chart; 0 is all

// Every request gets exactly one answer, in order, so the oldest one here is what an answer is about.
let asked = [];
// The order we were just told was placed. The next account says what became of it.
let justPlaced = null;

// ---- Small helpers ----

// Makes an element. Text is only ever set as text, never as HTML, because names and messages come from outside.
function make(tag, className, text) {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text !== undefined) element.textContent = text;
  return element;
}

// Changes the page only when it needs to, and says whether it did.
function setText(element, text) {
  if (element.textContent === text) return false;
  element.textContent = text;
  return true;
}

// What the mouse or a finger is down on. A list must not change under it, or the press would be lost.
let pressed = null;
let letGoSoon = 0;
const held = new Map(); // element -> its newest contents
document.addEventListener("pointerdown", (event) => {
  if (event.button !== 0) return;
  clearTimeout(letGoSoon);
  pressed = event.target;
});
for (const end of ["pointerup", "pointercancel"]) {
  // The click itself only comes after this, and on a touch screen a moment later.
  document.addEventListener(end, () => {
    clearTimeout(letGoSoon);
    letGoSoon = setTimeout(letGo, 100);
  });
}

function letGo() {
  pressed = null;
  for (const [element, content] of held) element.replaceChildren(content);
  held.clear();
}

const isPressed = (element) => pressed !== null && element.contains(pressed);

// Replaces what is in the element, but not while it is being pressed.
function redraw(element, content) {
  if (isPressed(element)) {
    held.set(element, content);
    return;
  }
  // Anything held back earlier is older than this.
  held.delete(element);
  element.replaceChildren(content);
}

const number = (value) => value.toLocaleString("en-GB");

function money(pence) {
  const whole = Math.floor(pence / 100);
  return `${number(whole)}.${String(pence % 100).padStart(2, "0")}`;
}

function change(pence, opening) {
  const sign = pence > 0 ? "+" : pence < 0 ? "−" : "";
  const percent = Math.abs((pence / opening) * 100).toFixed(2);
  return [`${sign}${money(Math.abs(pence))}`, `${sign}${percent}%`];
}

const clock = (time) => new Date(time).toLocaleTimeString("en-GB");

// Takes out commas between thousands only. 100,50 keeps its comma and is refused, rather than read as 10,050.
const withoutCommas = (typed) => (/^\d{1,3}(,\d{3})+(\.|$)/.test(typed) ? typed.replaceAll(",", "") : typed);

// Pounds as typed, to pence. Works on the text, because 100.55 * 100 is not exactly 10055.
function readPrice(text) {
  const typed = withoutCommas(text.trim().replace(/^£\s*/, ""));
  if (typed === "") return { problem: "Type a price, such as 100.50." };
  const parts = /^(\d*)(?:\.(\d*))?$/.exec(typed);
  if (!parts || typed === ".") return { problem: "Type the price in pounds, such as 100.50." };
  const [, pounds, pennies = ""] = parts;
  if (pennies.length > 2) return { problem: "Use at most two decimals. The smallest step is a penny." };
  if (pounds.length > 9) return { problem: "That price is too high." };
  const pence = Number(pounds || "0") * 100 + Number(pennies.padEnd(2, "0"));
  if (pence === 0) return { problem: "The price must be at least 0.01." };
  return { value: pence };
}

function readQuantity(text) {
  const typed = withoutCommas(text.trim());
  if (typed === "") return { problem: "Type how many shares." };
  if (!/^\d+$/.test(typed)) return { problem: "Type a whole number of shares." };
  const value = Number(typed);
  if (value === 0) return { problem: "The quantity must be at least 1." };
  if (value > 1000000) return { problem: "That is more shares than anyone can trade." };
  return { value };
}

const lastPrice = (stock) => books[stock]?.last ?? stocks[stock].opening;

// ---- The connection ----

function connect() {
  const scheme = location.protocol === "https:" ? "wss" : "ws";
  socket = new WebSocket(`${scheme}://${location.host}/ws`);
  lastHeard = Date.now();

  socket.onopen = () => {
    asked = [];
    const secret = localStorage.getItem(SECRET);
    if (secret) {
      ask({ type: "resume", secret });
    } else {
      // Another tab may have found out first that the market restarted, and thrown the secret away.
      if (account) leave();
      showAccount();
    }
    // `followAddress` asks for it again once the stocks have arrived.
    chart = null;
  };
  socket.onmessage = (event) => {
    lastHeard = Date.now();
    const message = JSON.parse(event.data);
    // Only now is it certain that the connection works.
    failures = 0;
    if (full || $("notice").textContent === LOST) notice("");
    full = false;
    hear[message.type]?.(message);
  };
  socket.onclose = lost;
}

function lost() {
  // The old socket may still have something to say, but it is too late.
  socket.onopen = socket.onmessage = socket.onclose = null;
  socket.close();
  socket = null;
  if (asked.some((request) => request.type === "place")) {
    result("The connection was lost before the market answered. Check your orders before trying again.", true);
  }
  asked = [];
  justPlaced = null;
  if (!full) notice(LOST);
  const wait = full ? FULL_RETRY_SECONDS : RETRY_SECONDS[Math.min(failures, RETRY_SECONDS.length - 1)];
  failures += 1;
  setTimeout(connect, wait * 1000);
  showMe();
  showTicket();
  showBots();
  showStress();
}

// A connection can die without a word, such as when a laptop sleeps or the wifi drops.
setInterval(() => socket && Date.now() - lastHeard > SILENCE && lost(), 1000);

// Forgets the account, because the market it was in has gone.
function leave() {
  myName = null;
  account = null;
  notice(
    PUBLIC
      ? "A new market has opened, so everyone starts again."
      : "The market has restarted, so everyone starts again. Join to keep trading.",
  );
}

// Joining or rejoining in one tab changes the others. This only hears about other tabs.
addEventListener("storage", (event) => {
  if (event.key === SECRET && event.newValue && !account && connected()) {
    ask({ type: "resume", secret: event.newValue });
  }
});

const connected = () => socket?.readyState === WebSocket.OPEN;

function ask(request) {
  asked.push(request);
  socket.send(JSON.stringify(request));
}

function askForChart() {
  chart = null;
  if (connected()) ask({ type: "chart", stock: open });
}

const hear = {
  stocks(message) {
    stocks = message.stocks;
    $("market").classList.remove("full");
    buildGrid();
    followAddress();
  },
  history(message) {
    recent = message.trades;
    lines = message.lines;
    firstNews = true;
    showRecent();
    showLines();
  },
  // Several times a second while anything changes. It may skip some, and it repeats the last trades.
  news(message) {
    const before = books;
    books = message.stocks;
    const newest = recent.at(-1)?.number ?? 0;
    const trades = message.trades.filter((trade) => trade.number > newest);
    if (trades.length) {
      recent = [...recent, ...trades].slice(-RECENT_KEPT);
      showRecent();
    }
    // The first news after the history cannot be compared with what came before it, but it has the trades since.
    const traded = firstNews
      ? (stock) => trades.some((trade) => trade.stock === stock)
      : (stock) => books[stock].volume !== before[stock].volume;
    firstNews = false;
    books.forEach(({ last }, stock) => {
      if (!traded(stock)) return;
      addToLine(stock, message.time, last);
      if (open === null) showLine(stock);
      if (chart?.stock === stock) {
        addPoint(chart.points, message.time, last);
        // The chart may already have some of these, if it was asked for after they happened.
        const latest = chart.trades.at(-1)?.number ?? 0;
        const more = message.trades.filter((trade) => trade.stock === stock && trade.number > latest);
        chart.trades = [...chart.trades, ...more].slice(-RECENT_KEPT);
        showChart();
        showStockTrades();
      }
    });
    showGrid();
    showStock();
    showMe();
  },
  chart(message) {
    asked.shift();
    // They may have opened another stock since.
    if (message.stock !== open) return;
    chart = { stock: message.stock, trades: message.trades, points: message.points };
    showChart();
    showStockTrades();
  },
  joined(message) {
    const request = asked.shift();
    localStorage.setItem(SECRET, message.secret);
    myName = message.name;
    if (request?.type === "start") {
      const next = open === null ? " Pick a stock to trade." : "";
      notice(`You are ${myName}, with £10,000 and 20 shares of every stock.${next}`, true);
    } else notice("");
    $("join-dialog").close();
  },
  join_again() {
    const { secret } = asked.shift();
    const newest = localStorage.getItem(SECRET);
    leave();
    // Another tab may have joined the new market already.
    if (newest && newest !== secret) ask({ type: "resume", secret: newest });
    else localStorage.removeItem(SECRET);
    showAccount();
  },
  bots(message) {
    bots = message;
    showBots();
  },
  stress(message) {
    stress = message;
    showStress();
  },
  account(message) {
    account = message;
    showAccount();
    if (justPlaced) {
      result(whatHappened(justPlaced));
      justPlaced = null;
    }
  },
  placed(message) {
    justPlaced = { ...asked.shift(), order: message.order };
    notice("");
  },
  cancelled() {
    asked.shift();
    notice("");
  },
  // The connection closes after this, and tries again later.
  full(message) {
    notice(message.message);
    full = true;
    // Empty tables would look broken. A page that was open before keeps what it shows.
    $("market").classList.toggle("full", stocks.length === 0);
  },
  refused(message) {
    const request = asked.shift();
    if (request?.type === "join") problem("name", message.message);
    else if (request?.type === "place") result(message.message, true);
    else if (request?.type === "chart") setTimeout(() => open === request.stock && !chart && askForChart(), 1000);
    else if (request?.type === "resume") setTimeout(() => !account && connected() && ask(request), 1000);
    else notice(message.message);
    // Makes the button work again.
    if (request?.type === "cancel") showOrders();
    showTicket();
  },
};

function whatHappened({ order, side, stock, quantity }) {
  const left = account.orders.find((own) => own.id === order)?.left ?? 0;
  const done = quantity - left;
  const did = side === "buy" ? "Bought" : "Sold";
  const code = stocks[stock].code;
  if (left === 0) return `${did} ${number(done)} ${code}.`;
  if (done === 0) return `Your order for ${number(left)} ${code} is waiting for someone to match it.`;
  return `${did} ${number(done)} ${code}. The other ${number(left)} are waiting for a match.`;
}

function notice(text, good = false) {
  setText($("notice"), text);
  $("notice").classList.toggle("good", good);
}

// ---- Which page is open ----

function followAddress() {
  const code = location.hash.slice(1);
  const found = stocks.findIndex((stock) => stock.code === code);
  const next = found === -1 ? null : found;
  const moved = next !== open;
  open = next;

  $("market").hidden = open !== null;
  $("stock").hidden = open === null;
  document.title = open === null ? TITLE : `${stocks[open].code} ${stocks[open].name}, Rust Exchange`;
  if (open !== null) {
    if (moved || chart?.stock !== open) askForChart();
    if (moved) {
      // The welcome, which says to pick a stock.
      if ($("notice").classList.contains("good")) notice("");
      closeTicket();
      ticketStock = open;
      fillTicket(null);
      scrollTo(0, 0);
    }
    showStock();
    showChart();
    showStockTrades();
  } else {
    closeTicket();
    showLines();
  }
  showAccount();
}

// ---- The market screen ----

// How each column is shown and sorted. `value` is what it sorts by.
const COLUMNS = [
  { key: "stock", heading: "Stock", className: "name", value: (stock) => stocks[stock].code },
  { key: "trend", heading: "Last hour", className: "trend" },
  { key: "last", heading: "Price", className: "last", value: lastPrice, text: (stock) => money(lastPrice(stock)) },
  { key: "change", heading: "Change", className: "roomy", value: changeOf, text: (stock) => changeText(stock)[0] },
  { key: "percent", heading: "%", className: "percent", value: (stock) => changeOf(stock) / stocks[stock].opening, text: (stock) => changeText(stock)[1] },
  { key: "volume", heading: "Volume", className: "roomy", value: (stock) => books[stock].volume, text: (stock) => number(books[stock].volume) },
  { key: "own", heading: "You own", className: "roomy", value: (stock) => owned(stock) ?? 0, text: (stock) => (account ? number(owned(stock)) : "–") },
];

let gridRows = []; // for each stock, its row and the cells that change
let sortedBy = null; // {key, up}, or null for the market's own order

function changeOf(stock) {
  return lastPrice(stock) - stocks[stock].opening;
}

function changeText(stock) {
  return books[stock].last === null ? ["–", "–"] : change(changeOf(stock), stocks[stock].opening);
}

function owned(stock) {
  const own = account?.shares[stock];
  return own && own.free + own.held;
}

const direction = (pence) => (pence > 0 ? "up" : pence < 0 ? "down" : "same");

function mark(element, pence) {
  element.classList.toggle("up", pence > 0);
  element.classList.toggle("down", pence < 0);
}

for (const { key, heading, className, value } of COLUMNS) {
  const cell = make("th", className);
  cell.scope = "col";
  cell.dataset.key = key;
  if (value) {
    const button = make("button", "", heading);
    button.type = "button";
    button.addEventListener("click", () => sortBy(key));
    cell.append(button);
  } else {
    cell.textContent = heading;
  }
  $("grid").tHead.rows[0].append(cell);
}

// The rows are built once and then only their contents change, so a click is never lost to a redraw.
function buildGrid() {
  gridRows = stocks.map(({ code, name }) => {
    const row = make("tr");
    row.dataset.code = code;
    const cells = { row };
    for (const { key, className } of COLUMNS) {
      cells[key] = make(key === "stock" ? "th" : "td", className);
      row.append(cells[key]);
    }
    cells.stock.scope = "row";
    const link = make("a", "", code);
    link.href = `#${code}`;
    link.append(make("small", "", name));
    cells.stock.append(link);
    // The whole row opens the stock. The link is there for the keyboard and for opening a new tab.
    row.addEventListener("click", (event) => {
      if (!event.target.closest("a")) location.hash = code;
    });
    return cells;
  });
  $("grid").tBodies[0].replaceChildren(...gridRows.map((cells) => cells.row));
}

function showGrid() {
  if (books.length === 0) return;
  gridRows.forEach((cells, stock) => {
    for (const { key, text } of COLUMNS) {
      if (!text) continue;
      const before = cells[key].textContent;
      if (setText(cells[key], text(stock)) && key === "last" && before !== "") flash(cells.last);
    }
    mark(cells.change, changeOf(stock));
    mark(cells.percent, changeOf(stock));
  });
  // Rows do not move under a mouse that may be about to press one, under a finger, or while the keyboard is on one.
  const mouseOver = $("grid").matches(":hover") && matchMedia("(hover: hover)").matches;
  const body = $("grid").tBodies[0];
  if (!mouseOver && !isPressed(body) && !body.matches(":focus-within")) placeRows();
}

// The first press puts the biggest first, or A first for the names. The next turns it round.
function sortBy(key) {
  sortedBy = { key, up: sortedBy?.key === key ? !sortedBy.up : key === "stock" };
  for (const cell of $("grid").tHead.rows[0].cells) {
    if (cell.dataset.key === key) cell.setAttribute("aria-sort", sortedBy.up ? "ascending" : "descending");
    else cell.removeAttribute("aria-sort");
  }
  if (books.length > 0) placeRows();
}

function placeRows() {
  const order = stocks.map((_, stock) => stock);
  if (sortedBy) {
    const { value } = COLUMNS.find((column) => column.key === sortedBy.key);
    const turn = sortedBy.up ? 1 : -1;
    order.sort((a, b) => {
      const [first, second] = [value(a), value(b)];
      return first < second ? -turn : first > second ? turn : a - b;
    });
  }
  const body = $("grid").tBodies[0];
  order.forEach((stock, place) => {
    const { row } = gridRows[stock];
    if (body.rows[place] !== row) body.insertBefore(row, body.rows[place]);
  });
}

// ---- The small lines ----

const HOUR = 3600000;
const LINE_POINTS = 120;
let lines = []; // for each stock, [time, price] points, oldest first

// One point for each second, as the server keeps them.
function addPoint(points, time, price) {
  const last = points.at(-1);
  if (last && time <= last[0]) return;
  if (last && Math.floor(last[0] / 1000) === Math.floor(time / 1000)) points.pop();
  points.push([time, price]);
  if (points.length > POINTS_KEPT) points.shift();
}

function addToLine(stock, time, price) {
  const line = lines[stock];
  if (!line) return;
  addPoint(line, time, price);
  // Too many to see: keep every other one, and always the newest.
  if (line.length > LINE_POINTS) lines[stock] = line.filter((_, place) => (line.length - 1 - place) % 2 === 0);
}

function showLines() {
  gridRows.forEach((_, stock) => showLine(stock));
}

// The same picture as the big chart, without the numbers: steps, with the opening price dotted.
function showLine(stock) {
  const cell = gridRows[stock]?.trend;
  if (!cell || !lines[stock]) return;
  const width = 200;
  const height = 40;
  const { opening } = stocks[stock];
  const end = Math.max(Date.now(), lines[stock].at(-1)?.[0] ?? 0);
  const start = Math.max(end - HOUR, Math.min(lines[stock][0]?.[0] ?? end, end - 1000));
  // The last price before the hour still stood when it began.
  const before = lines[stock].findLast(([time]) => time < start);
  const shown = lines[stock].filter(([time]) => time >= start);
  const prices = [opening, ...(before ? [before[1]] : []), ...shown.map(([, price]) => price)];
  const low = Math.min(...prices);
  // At least 20p from top to bottom, so that a penny does not look like a crash.
  const range = Math.max(Math.max(...prices) - low, 20);
  const x = (time) => (((time - start) / (end - start)) * width).toFixed(1);
  const y = (price) => (height - 4 - ((price - low) / range) * (height - 8)).toFixed(1);

  // The words are in the other columns, so this is hidden from screen readers. The strokes keep their width when stretched.
  const svg = draw("svg", { viewBox: `0 0 ${width} ${height}`, preserveAspectRatio: "none", "aria-hidden": "true" });
  const still = { "vector-effect": "non-scaling-stroke" };
  svg.append(draw("line", { class: "opening", x1: 0, x2: width, y1: y(opening), y2: y(opening), ...still }));
  let path = before ? `M0 ${y(before[1])}` : "";
  for (const [time, price] of shown) path += path ? `H${x(time)}V${y(price)}` : `M${x(time)} ${y(price)}`;
  if (path) svg.append(draw("path", { class: direction(prices.at(-1) - opening), d: `${path}H${width}`, ...still }));
  cell.replaceChildren(svg);
}

// Now moves on even when nothing trades.
setInterval(() => open === null && !document.hidden && showLines(), 5000);

// ---- Bids and offers ----

function showLevel(cells, stock, level) {
  showSide(cells.bidButton, cells.bidQuantity, cells.bid, books[stock].buys[level], stock, "buy");
  showSide(cells.offerButton, cells.offerQuantity, cells.offer, books[stock].sells[level], stock, "sell");
}

function showSide(button, quantityCell, cell, offer, stock, side) {
  button.hidden = !offer;
  if (!offer) {
    setText(quantityCell, "");
    cell.classList.remove("mine");
    return;
  }
  const [pence, quantity] = offer;
  const before = button.dataset.pence;
  button.dataset.pence = pence;
  if (setText(button, money(pence)) && before !== undefined) flash(button);
  button.setAttribute("aria-label", `${side === "buy" ? "Sell" : "Buy"} ${stocks[stock].code} at ${money(pence)}`);
  setText(quantityCell, number(quantity));
  cell.classList.toggle("mine", isMine(stock, side, pence));
}

const isMine = (stock, side, pence) =>
  account?.orders.some((own) => own.stock === stock && own.side === side && own.price === pence) ?? false;

const calm = matchMedia("(prefers-reduced-motion: reduce)");
function flash(element) {
  // In a stress test every price changes all the time, so a flash says nothing.
  if (!calm.matches && !stress?.traders) element.animate([{ backgroundColor: "#ffffff40" }, { backgroundColor: "#ffffff00" }], 500);
}

// Builds a table from [heading, className, cell(item)] columns. `cell` returns text or an element.
function list(columns, items, className) {
  const table = make("table");
  const head = make("tr");
  for (const [heading, columnClass] of columns) {
    const cell = make("th", columnClass, heading);
    cell.scope = "col";
    head.append(cell);
  }
  const top = make("thead");
  top.append(head);
  const body = make("tbody");
  for (const item of items) {
    const line = make("tr");
    for (const [, columnClass, cell] of columns) {
      const box = make("td", [columnClass, className?.(item, cell)].filter(Boolean).join(" "));
      box.append(cell(item));
      line.append(box);
    }
    body.append(line);
  }
  table.append(top, body);
  return table;
}

function stockLink(index) {
  const link = make("a", "", stocks[index].code);
  link.href = `#${stocks[index].code}`;
  return link;
}

const sideWord = ({ side }) => make("span", `side-${side}`, side === "buy" ? "Buy" : "Sell");

function cancelButton(order) {
  const button = make("button", "cancel", "Cancel");
  button.type = "button";
  button.setAttribute("aria-label", `Cancel ${order.side} ${order.left} ${stocks[order.stock].code} at ${money(order.price)}`);
  button.addEventListener("click", () => {
    if (!connected()) return;
    button.disabled = true;
    ask({ type: "cancel", order: order.id });
  });
  return button;
}

function showRecent() {
  // Trades are numbered from 1, so the last number is how many there have been.
  const count = recent.at(-1)?.number;
  setText($("trades-count"), count ? `${number(count)} so far` : "");
  const columns = [
    ["Time", "left", (trade) => clock(trade.time)],
    ["Stock", "left", (trade) => stockLink(trade.stock)],
    ["Price", "", (trade) => money(trade.price)],
    ["Qty", "", (trade) => number(trade.quantity)],
  ];
  redraw(
    $("all-trades"),
    recent.length ? list(columns, recent.toReversed()) : make("p", "empty", "Nothing has traded yet."),
  );
}

function showOrders() {
  const columns = [
    ["Side", "left", sideWord],
    ["Left", "", (order) => number(order.left)],
    ["Price", "", (order) => money(order.price)],
    ["", "", cancelButton],
  ];
  const all = (account?.orders ?? []).toReversed();
  const nothing = !account
    ? PUBLIC ? "Start trading to place orders." : "Join the market to place orders."
    : "No orders waiting.";
  const withStock = [["Stock", "left", (order) => stockLink(order.stock)], ...columns];
  redraw($("all-orders"), all.length ? list(withStock, all) : make("p", "empty", nothing));
  const here = all.filter((order) => order.stock === open);
  redraw($("stock-orders"), here.length ? list(columns, here) : make("p", "empty", nothing));
}

// ---- The bots ----

function showBots() {
  $("bots-switch").disabled = !connected() || !bots;
  if (!bots) return;
  setText($("bots-title"), PUBLIC ? "Bots, best first" : `Bots are ${bots.on ? "on" : "off"}`);
  setText($("bots-switch"), `Turn ${bots.on ? "off" : "on"}`);
  const columns = [
    ["Bot", "left", (bot) => bot.name],
    ["Habit", "left", (bot) => bot.habit],
    ["Worth", "", (bot) => `£${money(bot.worth)}`],
    ["Against doing nothing", "", aheadText],
  ];
  const all = $("bots-all").getAttribute("aria-expanded") === "true";
  $("bots-all").hidden = bots.scores.length <= BEST_BOTS;
  setText($("bots-all"), all ? "Show the best" : `Show all ${bots.scores.length}`);
  $("bots").classList.toggle("all", all);
  $("bots").replaceChildren(list(columns, all ? bots.scores : bots.scores.slice(0, BEST_BOTS)));
}

$("bots-all").addEventListener("click", ({ currentTarget }) => {
  currentTarget.setAttribute("aria-expanded", String(currentTarget.getAttribute("aria-expanded") !== "true"));
  showBots();
});

function aheadText({ ahead }) {
  const sign = ahead > 0 ? "+" : ahead < 0 ? "−" : "";
  return make("span", direction(ahead), `${sign}£${money(Math.abs(ahead))}`);
}

// Not through `ask`: the answer is that every page hears the new state.
$("bots-switch").addEventListener("click", () => {
  if (connected() && bots) socket.send(JSON.stringify({ type: "bots", on: !bots.on }));
});

// ---- The stress test ----

function showStress() {
  const { traders, seconds_left: left, line } = stress ?? { traders: 0, line: [] };
  const on = traders > 0;
  for (const button of $("stress-sizes").querySelectorAll("button")) {
    button.disabled = !connected() || !stress;
    if (button.id !== "stress-stop") button.setAttribute("aria-pressed", String(Number(button.dataset.traders) === traders));
  }
  $("stress-stop").hidden = !on;
  setText($("stress-title"), on ? `Stress test: ${number(traders)} traders` : "Stress test is off");
  setText($("stress-left"), on ? `${Math.floor(left / 60)}:${String(left % 60).padStart(2, "0")} left` : "");
  $("stress-result").hidden = line.length === 0;
  if (line.length === 0) return;
  setText($("stress-requests"), number(stress.requests));
  setText($("stress-trades"), number(stress.trades));
  setText($("stress-typical"), waitText(stress.typical));
  setText($("stress-slow"), waitText(stress.slow));
  setText($("stress-note"), `${on ? "" : "The end of the last run. "}Waits are inside the server, without the network.`);
  $("stress-line").replaceChildren(stressLine(line));
}

const waitText = (micros) => (micros < 1000 ? `${micros} µs` : `${(micros / 1000).toFixed(micros < 10000 ? 1 : 0)} ms`);

// Requests in each second of the last minute, from nothing at the bottom. Now is at the right.
function stressLine(line) {
  const [width, height] = [300, 40];
  const most = Math.max(...line, 1);
  const x = (place) => (width - (line.length - 1 - place) * (width / 59)).toFixed(1);
  const y = (count) => (height - 2 - (count / most) * (height - 4)).toFixed(1);
  const svg = draw("svg", {
    viewBox: `0 0 ${width} ${height}`, preserveAspectRatio: "none", role: "img",
    "aria-label": `Requests a second over the last minute, ${number(most)} at most`,
  });
  const path = line.map((count, place) => `${place ? "L" : "M"}${x(place)} ${y(count)}`).join("");
  svg.append(draw("path", { class: "same", d: path, "vector-effect": "non-scaling-stroke" }));
  return svg;
}

// As with the bots, the answer is that every page hears of it.
$("stress-sizes").addEventListener("click", (event) => {
  const button = event.target.closest("button");
  if (button && connected()) socket.send(JSON.stringify({ type: "stress", traders: Number(button.dataset.traders) }));
});

// ---- You ----

function showMe() {
  $("me").hidden = !account;
  $("join-open").hidden = Boolean(account) || !connected() || stocks.length === 0 || localStorage.getItem(SECRET) !== null;
  if (!account || stocks.length === 0) return;
  const shares = account.shares.reduce((sum, own, stock) => sum + (own.free + own.held) * lastPrice(stock), 0);
  setText($("my-name"), `${myName}, worth`);
  setText($("my-worth"), `£${money(account.free_cash + account.held_cash + shares)}`);
  setText($("my-cash"), `£${money(account.free_cash)}`);
}

function showAccount() {
  showMe();
  showOrders();
  showGrid();
  showStock();
  showTicket();
}

// ---- One stock's page ----

const bookRows = [];
for (let level = 0; level < LEVELS_IN_BOOK; level++) {
  const line = make("tr");
  const cells = {
    line,
    bidQuantity: make("td", "bid"),
    bid: make("td", "bid"),
    offer: make("td", "offer"),
    offerQuantity: make("td", "offer"),
    bidButton: make("button", "price"),
    offerButton: make("button", "price"),
  };
  for (const [button, side] of [[cells.bidButton, "sell"], [cells.offerButton, "buy"]]) {
    button.type = "button";
    button.addEventListener("click", () => openTicket(open, side, Number(button.dataset.pence)));
  }
  cells.bid.append(cells.bidButton);
  cells.offer.append(cells.offerButton);
  line.append(cells.bidQuantity, cells.bid, cells.offer, cells.offerQuantity);
  $("book").tBodies[0].append(line);
  bookRows.push(cells);
}

function showStock() {
  if (open === null || books.length === 0) return;
  const { code, name, opening } = stocks[open];
  const { last, high, low, volume } = books[open];
  setText($("stock-name"), name);
  setText($("stock-code"), code);
  setText($("stock-last"), `£${money(lastPrice(open))}`);
  const [amount, percent] = change((last ?? opening) - opening, opening);
  mark($("stock-change"), changeOf(open));
  setText($("stock-change"), last === null ? "No trades yet" : `${amount} (${percent}) since opening`);

  const { buys, sells } = books[open];
  bookRows.forEach((cells, level) => {
    showLevel(cells, open, level);
    // Five rows always, so the page does not jump while the market maker replaces its offers.
    cells.line.hidden = level >= 5 && !buys[level] && !sells[level];
  });

  const own = account?.shares[open];
  const shares = own && own.free + own.held;
  const facts = [
    ["Opening price", money(opening)],
    ["High", high === null ? "–" : money(high)],
    ["Low", low === null ? "–" : money(low)],
    ["Shares traded", number(volume)],
  ];
  if (own) facts.push(["You own", number(shares)], ["Your shares are worth", `£${money(shares * lastPrice(open))}`]);
  $("facts").replaceChildren(
    ...facts.map(([term, value]) => {
      const line = make("div");
      line.append(make("dt", "", term), make("dd", "", value));
      return line;
    }),
  );
}

function showStockTrades() {
  const trades = chart?.trades ?? [];
  const columns = [
    ["Time", "left", (trade) => clock(trade.time)],
    ["Price", "", (trade) => money(trade.price)],
    ["Qty", "", (trade) => number(trade.quantity)],
  ];
  const latest = trades.toReversed();
  const nothing = chart ? "Nothing has traded in this stock yet." : "Loading trades…";
  $("stock-trades").replaceChildren(latest.length ? list(columns, latest) : make("p", "empty", nothing));
}

// ---- The chart ----

const SVG = "http://www.w3.org/2000/svg";
function draw(tag, attributes, text) {
  const element = document.createElementNS(SVG, tag);
  for (const [name, value] of Object.entries(attributes)) element.setAttribute(name, value);
  if (text !== undefined) element.textContent = text;
  return element;
}

// Round steps of 1, 2 or 5 pence, pounds and so on, giving about four lines.
function stepFor(range) {
  const rough = range / 4;
  const power = 10 ** Math.floor(Math.log10(Math.max(rough, 1)));
  return [1, 2, 5, 10].map((times) => times * power).find((step) => step >= rough);
}

let points = []; // what is drawn, for reading prices off it: {x, y, trade}
let pointerX = null;

function showChart() {
  const box = $("chart");
  points = [];
  if (open === null || !chart || chart.points.length === 0) {
    box.replaceChildren(make("p", "empty", chart ? "The chart starts with the first trade." : "Loading the chart…"));
    return;
  }

  const width = box.clientWidth;
  const height = box.clientHeight;
  const { opening } = stocks[open];
  const trades = chart.points.map(([time, price]) => ({ time, price }));
  // The server's clock and this one may differ, so the last trade is never cut off.
  const end = Math.max(Date.now(), trades.at(-1).time);
  // A young market has nothing to show before its first trade, so the chart starts there.
  const oldest = Math.min(trades[0].time, end - 1000);
  const start = minutes ? Math.max(end - minutes * 60000, oldest) : oldest;

  // The price holds between trades, so the line starts from the last trade before the time shown.
  const first = trades.findIndex((trade) => trade.time >= start);
  const before = first === -1 ? trades.at(-1) : trades[first - 1];
  const shown = first === -1 ? [] : trades.slice(first);

  const prices = shown.map((trade) => trade.price).concat(before ? before.price : [], opening);
  let low = Math.min(...prices);
  let high = Math.max(...prices);
  const step = stepFor(Math.max(high - low, 8));
  low = Math.floor(low / step) * step - step / 2;
  high = Math.ceil(high / step) * step + step / 2;

  const plot = { left: 0, right: width - 68, top: 6, bottom: height - 26 };
  const x = (time) => plot.left + ((time - start) / (end - start)) * (plot.right - plot.left);
  const y = (price) => plot.bottom - ((price - low) / (high - low)) * (plot.bottom - plot.top);

  const svg = draw("svg", {
    role: "img",
    "aria-label": `Price of ${stocks[open].name}, from ${clock(start)} to ${clock(end)}. The trades are listed below.`,
  });
  for (let price = Math.ceil(low / step) * step; price <= high; price += step) {
    svg.append(
      draw("line", { class: "grid", x1: plot.left, x2: plot.right, y1: y(price), y2: y(price) }),
      draw("text", { x: plot.right + 8, y: y(price) + 5 }, money(Math.round(price))),
    );
  }
  svg.append(draw("line", { class: "opening", x1: plot.left, x2: plot.right, y1: y(opening), y2: y(opening) }));
  const shortTime = (time) => clock(time).slice(0, minutes === 5 || end - start < 300000 ? 8 : 5);
  for (const [share, anchor] of [[0, "start"], [0.5, "middle"], [1, "end"]]) {
    const at = plot.left + share * (plot.right - plot.left);
    svg.append(draw("text", { x: at, y: height - 6, "text-anchor": anchor }, shortTime(start + share * (end - start))));
  }

  // Steps, not slopes: nothing traded at the prices in between.
  let path = "";
  if (before) {
    path = `M${plot.left} ${y(before.price)}`;
    points.push({ x: plot.left, y: y(before.price), trade: before });
  }
  for (const trade of shown) {
    path += path ? `H${x(trade.time)}V${y(trade.price)}` : `M${x(trade.time)} ${y(trade.price)}`;
    points.push({ x: x(trade.time), y: y(trade.price), trade });
  }
  svg.append(draw("path", { class: `price-line ${direction(points.at(-1).trade.price - opening)}`, d: `${path}H${plot.right}` }));

  const cross = draw("line", { class: "cross", y1: plot.top, y2: plot.bottom, visibility: "hidden" });
  const dot = draw("circle", { class: "dot", r: 5, cx: plot.right, cy: points.at(-1).y });
  svg.append(cross, dot);
  const reading = make("div", "reading");
  reading.hidden = true;
  box.replaceChildren(svg, reading);
  readChart();
}

// Shows the price at the pointer: that of the last point at or before it.
function readChart() {
  const box = $("chart");
  const [cross, dot, reading] = [".cross", ".dot", ".reading"].map((name) => box.querySelector(name));
  if (!cross) return;
  const right = box.clientWidth - 68;
  const at = pointerX === null ? null : Math.min(pointerX, right);
  const point = at === null ? points.at(-1) : (points.findLast((each) => each.x <= at) ?? points[0]);
  cross.setAttribute("visibility", at === null ? "hidden" : "visible");
  cross.setAttribute("x1", at ?? 0);
  cross.setAttribute("x2", at ?? 0);
  dot.setAttribute("cx", at === null ? right : Math.max(at, point.x));
  dot.setAttribute("cy", point.y);
  reading.hidden = at === null;
  if (at === null) return;
  setText(reading, `£${money(point.trade.price)}, traded at ${clock(point.trade.time)}`);
  const room = right - reading.offsetWidth;
  reading.style.left = `${Math.max(0, Math.min(at + 10, room))}px`;
}

$("chart").addEventListener("pointermove", (event) => {
  pointerX = Math.max(0, event.clientX - $("chart").getBoundingClientRect().left);
  readChart();
});
for (const leaving of ["pointerleave", "pointercancel"]) {
  $("chart").addEventListener(leaving, () => {
    pointerX = null;
    readChart();
  });
}
new ResizeObserver(() => showChart()).observe($("chart"));
// The right-hand edge is now, so it moves on even when nothing trades.
setInterval(() => open !== null && !document.hidden && showChart(), 1000);

function showRanges() {
  for (const button of $("ranges").children) {
    button.setAttribute("aria-pressed", String(Number(button.dataset.minutes) === minutes));
  }
}
$("ranges").addEventListener("click", (event) => {
  const button = event.target.closest("button");
  if (!button) return;
  minutes = Number(button.dataset.minutes);
  showRanges();
  showChart();
});

// ---- The order form ----

let ticketStock = 0;
const ticket = $("ticket");
const ticketDialog = $("ticket-dialog");
const phone = matchMedia("(max-width: 700px)");

const chosenSide = () => ticket.elements.side.value;

function problem(field, text) {
  setText($(`${field}-problem`), text);
  $(field).setAttribute("aria-invalid", String(text !== ""));
}

function result(text, isProblem = false) {
  setText($("result"), text);
  $("result").classList.toggle("problem", isProblem);
}

function fillTicket(pence) {
  if (pence !== null) $("price").value = money(pence);
  else $("price").value = "";
  if (!$("quantity").value) $("quantity").value = "10";
  problem("price", "");
  problem("quantity", "");
  result("");
  showTicket();
}

// On a phone the form opens in a dialog. Anywhere wider it is always on the page.
function openTicket(stock, side, pence) {
  ticketStock = stock;
  ticket.elements.side.value = side;
  fillTicket(pence);
  if (phone.matches) {
    ticketDialog.append(ticket);
    ticketDialog.showModal();
  }
  $("quantity").focus();
  $("quantity").select();
}

function closeTicket() {
  if (ticketDialog.open) ticketDialog.close();
  $("ticket-panel").append(ticket);
}
ticketDialog.addEventListener("close", () => {
  $("ticket-panel").append(ticket);
  if (open !== null) ticketStock = open;
  showTicket();
});
phone.addEventListener("change", closeTicket);

function showTicket() {
  if (stocks.length === 0) return;
  const side = chosenSide();
  const { code, name } = stocks[ticketStock];
  const verb = side === "buy" ? "Buy" : "Sell";
  ticket.dataset.side = side;
  setText($("ticket-title"), `${name} (${code})`);

  const price = readPrice($("price").value).value;
  const quantity = readQuantity($("quantity").value).value;
  // A trade can happen at a better price than you asked for, never a worse one.
  setText($("total-label"), side === "buy" ? "Costs at most" : "Pays at least");
  setText($("total"), price && quantity ? `£${money(price * quantity)}` : "–");
  setText($("have-label"), side === "buy" ? "Your free cash" : "Your free shares");
  const have = !account ? "–" : side === "buy" ? `£${money(account.free_cash)}` : number(account.shares[ticketStock].free);
  setText($("have"), have);
  setText($("send"), account ? `${verb}${quantity ? ` ${number(quantity)}` : ""} ${code}` : PUBLIC ? "Start trading" : "Join to trade");
  $("send").disabled = !connected() || asked.some((request) => request.type === "place");
}

for (const event of ["input", "change"]) {
  ticket.addEventListener(event, () => {
    problem("price", "");
    problem("quantity", "");
    result("");
    showTicket();
  });
}

ticket.addEventListener("submit", (event) => {
  event.preventDefault();
  if (!connected()) return;
  if (!account) {
    openJoin();
    return;
  }
  const price = readPrice($("price").value);
  const quantity = readQuantity($("quantity").value);
  problem("price", price.problem ?? "");
  problem("quantity", quantity.problem ?? "");
  if (price.problem) $("price").focus();
  else if (quantity.problem) $("quantity").focus();
  if (price.problem || quantity.problem) return;

  result("");
  ask({ type: "place", stock: ticketStock, side: chosenSide(), price: price.value, quantity: quantity.value });
  showTicket();
});

$("phone-bar").addEventListener("click", (event) => {
  const side = event.target.dataset.side;
  if (!side || books.length === 0) return;
  // Start from the price that would trade now.
  const best = (side === "buy" ? books[open].sells : books[open].buys)[0];
  openTicket(open, side, best ? best[0] : null);
});

// ---- Joining ----

function openJoin() {
  if (!connected()) return;
  // Joined in another tab: a second name would throw the first account away.
  const secret = localStorage.getItem(SECRET);
  if (secret) {
    ask({ type: "resume", secret });
    return;
  }
  if (PUBLIC) {
    // A second press before the answer would only be refused.
    if (!asked.some((request) => request.type === "start")) ask({ type: "start" });
    return;
  }
  problem("name", "");
  $("join-dialog").showModal();
}
$("join-open").addEventListener("click", openJoin);
$("join").addEventListener("submit", (event) => {
  event.preventDefault();
  if (connected() && !asked.some((request) => request.type === "join")) {
    const secret = localStorage.getItem(SECRET);
    ask(secret ? { type: "resume", secret } : { type: "join", name: $("name").value });
  }
});

addEventListener("hashchange", followAddress);
$("ticket-panel").append(ticket);
showRanges();
if (PUBLIC) setText($("bots-title"), "Bots, best first");
notice("");
connect();
