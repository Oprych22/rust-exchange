// Tests the page in a real browser: `cargo build -p market-server && node server/tests/page.cjs`.
// Each scenario has its own server and runs at the same time as the others. Uses Chrome, and playwright-core
// from `npm install --no-save playwright-core` or from the folder in PLAYWRIGHT.
"use strict";
const { chromium } = require(process.env.PLAYWRIGHT ?? "playwright-core");
const { spawn } = require("node:child_process");
const net = require("node:net");
const path = require("node:path");

const PROGRAM = path.join(__dirname, "../../target/debug/market-server");
const running = new Set();

async function startServer(port, isPublic) {
  const env = { ...process.env, MARKET_ADDR: `127.0.0.1:${port}`, ...(isPublic && { MARKET_PUBLIC: "1" }) };
  const server = spawn(PROGRAM, { env });
  running.add(server);
  await new Promise((ready, failed) => {
    server.stdout.once("data", ready);
    server.once("exit", () => failed(new Error(`no server on port ${port}`)));
  });
  return server;
}

// Stands in for Cloudflare and its tunnel: says where each visitor comes from, on the first request of each connection.
// A WebSocket always has a connection of its own.
function startTunnel(port, to) {
  const tunnel = net.createServer((visitor) => {
    const server = net.connect(to, "127.0.0.1");
    visitor.once("data", (first) => {
      const end = first.indexOf("\r\n") + 2;
      server.write(Buffer.concat([first.subarray(0, end), Buffer.from("CF-Connecting-IP: 192.0.2.1\r\n"), first.subarray(end)]));
      visitor.pipe(server);
    });
    server.pipe(visitor);
    for (const [one, other] of [[visitor, server], [server, visitor]]) {
      one.on("error", () => other.destroy());
      one.on("close", () => other.destroy());
    }
  });
  return new Promise((ready) => tunnel.listen(port, "127.0.0.1", () => ready(tunnel)));
}

async function stopServer(server) {
  running.delete(server);
  if (server.exitCode !== null || server.signalCode !== null) return; // the scenario stopped it
  const gone = new Promise((done) => server.once("exit", done));
  server.kill("SIGKILL");
  await gone;
}

// Waits until the element's text matches.
async function shows(page, selector, pattern, timeout = 5000) {
  const matches = ([s, p]) => new RegExp(p).test(document.querySelector(s)?.innerText ?? "");
  await page.waitForFunction(matches, [selector, pattern.source], { timeout }).catch(async () => {
    throw new Error(`${selector} should show ${pattern}, but shows "${await page.locator(selector).innerText()}"`);
  });
}

function equal(actual, expected, what) {
  if (actual !== expected) throw new Error(`${what}: expected ${expected}, got ${actual}`);
}

async function join(page, name) {
  await page.click("#join-open");
  await page.fill("#name", name);
  await page.press("#name", "Enter");
  await shows(page, "#me", new RegExp(name));
}

const go = (page, code) => page.evaluate((hash) => (location.hash = hash), code);

// Opens the first stock and presses its best offer.
async function pressOffer(page) {
  await go(page, "TDW");
  await page.locator("#book .price").nth(1).click();
}

const codes = (page) => page.locator("#grid tbody a").evaluateAll((links) => links.map((link) => link.hash.slice(1)).join(" "));

const scenarios = {
  async "two people trade, on a computer and a phone"({ open }) {
    const ann = await open({ width: 1920, height: 1080 });
    const bob = await open({ width: 390, height: 844 });
    equal(await ann.evaluate(() => document.documentElement.scrollHeight <= innerHeight), true, "all stocks fit");
    await join(ann, "Ann");
    await join(bob, "Bob");
    await pressOffer(ann);
    equal(await ann.inputValue("#price"), "100.05", "the price pressed");
    await ann.click("#send");
    await shows(ann, "#result", /Bought 10 TDW/);
    await ann.fill("#price", "100.01");
    await ann.fill("#quantity", "7");
    await ann.click("#send");
    await shows(ann, "#result", /waiting/);
    await ann.fill("#price", "500");
    await ann.fill("#quantity", "100");
    await ann.click("#send");
    await shows(ann, "#result", /not have enough free cash/);
    await go(ann, "");
    await shows(ann, "#all-orders", /100\.01/);

    await bob.evaluate(() => (location.hash = "TDW"));
    await bob.click("#phone-bar .sell");
    equal(await bob.inputValue("#price"), "100.01", "the best bid is Ann's");
    await bob.fill("#quantity", "7");
    await bob.click("#send");
    await shows(bob, "#result", /Sold 7 TDW/);
    await shows(ann, "#all-orders", /No orders/);

    await ann.evaluate(() => (location.hash = "TDW"));
    await shows(ann, "#stock-trades", /100\.01/);
    await ann.waitForSelector("#chart .price-line", { state: "attached" });
    await ann.fill("#price", "90");
    await ann.fill("#quantity", "1");
    await ann.click("#send");
    await ann.click("#stock-orders .cancel");
    await shows(ann, "#stock-orders", /No orders/);
    await bob.reload();
    await shows(bob, "#me", /Bob/);
    for (const width of [320, 390, 1100]) {
      await bob.setViewportSize({ width, height: 800 });
      equal(await bob.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true, `fits ${width}`);
    }
  },

  async "the list of stocks sorts, moves and opens"({ open }) {
    const ann = await open({ width: 1920, height: 1080 });
    const listed = "TDW QFP MBY LRK CKM NBH SKM BCM";
    equal(await codes(ann), listed, "the order at first");
    equal(await ann.locator("#market .price").count(), 0, "bids and offers on the market screen");
    await join(ann, "Ann");

    // Marrowby goes up and Quillfeather goes down.
    for (const [code, place, side] of [["MBY", 1, "up"], ["QFP", 0, "down"]]) {
      await go(ann, code);
      await ann.locator("#book .price").nth(place).click();
      await ann.click("#send");
      await shows(ann, "#result", /(Bought|Sold) 10/);
      await ann.waitForSelector(`#stock-change.${side}`);
    }
    await go(ann, "");
    const row = (code) => `#grid tr[data-code=${code}]`;
    await shows(ann, row("MBY"), /\+0\.05\s+\+0\.27%\s+10\s+30/);
    await shows(ann, row("QFP"), /−0\.05\s+−0\.12%\s+10\s+10/);
    await ann.waitForSelector(`${row("MBY")} svg .up`, { state: "attached" });
    await ann.waitForSelector(`${row("QFP")} svg .down`, { state: "attached" });

    const heading = (name) => ann.locator("#grid thead").getByRole("button", { name, exact: true });
    await heading("%").click();
    equal((await codes(ann)).split(" ")[0], "MBY", "the biggest riser first");
    equal(await ann.locator("#grid th[aria-sort=descending]").innerText(), "%", "the sorted column says so");
    await heading("%").click();
    equal((await codes(ann)).split(" ")[0], "QFP", "the biggest faller first");
    await heading("Price").click();
    equal((await codes(ann)).split(" ")[0], "SKM", "the highest price first");
    await heading("Stock").click();
    equal(await codes(ann), listed.split(" ").sort().join(" "), "by code");

    // Anywhere on the row opens the stock, and a page opened later has the same lines.
    await ann.locator(`${row("CKM")} td`).last().click();
    await shows(ann, "#stock-name", /Copperknoll/);
    const later = await open({ width: 390, height: 844 });
    await later.waitForSelector(`${row("MBY")} svg .up`, { state: "attached" });
    await later.setViewportSize({ width: 320, height: 700 });
    equal(await later.evaluate(() => document.documentElement.scrollWidth), 320, "the width on the smallest phone");

    // Each heading ends where its numbers end, on a computer and on a phone.
    await go(ann, "");
    for (const page of [ann, later]) {
      const apart = await page.evaluate(() => {
        const end = (cell) => {
          const range = document.createRange();
          range.selectNodeContents(cell.querySelector("button") ?? cell);
          return range.getBoundingClientRect().right;
        };
        const [heading, first] = document.querySelectorAll("#grid tr");
        const shown = [2, 3, 4, 5, 6].filter((place) => first.cells[place].offsetWidth > 0);
        return Math.max(...shown.map((place) => Math.abs(end(heading.cells[place]) - end(first.cells[place]))));
      });
      equal(apart <= 1, true, "headings line up with their numbers");
    }

    // A row that would move keeps the keyboard's place.
    await ann.mouse.move(5, 5);
    await heading("Volume").click();
    await ann.mouse.move(5, 5);
    await ann.locator(`${row("BCM")} a`).focus();
    await ann.evaluate(() => {
      books[7].volume = 1e6;
      showGrid();
    });
    equal(await ann.evaluate(() => document.activeElement.hash), "#BCM", "the row in focus");
  },

  async "prices are read as typed"({ open }) {
    const ann = await open();
    await join(ann, "Ann");
    await pressOffer(ann);
    for (const [typed, total] of [["100.5", "£1,005.00"], ["£1,000.05", "£10,000.50"], [".5", "£5.00"], ["100.55", "£1,005.50"]]) {
      await ann.fill("#price", typed);
      equal(await ann.innerText("#total"), total, `10 at ${typed}`);
    }
    for (const [typed, problem] of [["100.555", /two decimals/], ["", /Type a price/], ["0", /at least/], ["abc", /in pounds/], ["100,50", /in pounds/]]) {
      await ann.fill("#price", typed);
      await ann.click("#send");
      await shows(ann, "#price-problem", problem);
    }
    await ann.fill("#price", "100");
    await ann.fill("#quantity", "1.5");
    await ann.click("#send");
    await shows(ann, "#quantity-problem", /whole number/);
  },

  async "a market restart reaches every tab"({ open, restart }) {
    const one = await open();
    await join(one, "Ann");
    const two = await open({}, one);
    await shows(two, "#me", /Ann/);
    await restart();
    for (const tab of [one, two]) await tab.waitForSelector("#join-open", { state: "visible", timeout: 9000 });
    equal(await two.isVisible("#me"), false, "the old account is gone");
    for (const tab of [one, two]) await shows(tab, "#notice", /restarted/);
    await join(one, "Ann again");
    await shows(two, "#me", /Ann again/);
    for (const tab of [one, two]) equal(await tab.innerText("#notice"), "", "the notice has gone");
  },

  async "joining in one tab joins the others"({ open }) {
    const one = await open();
    const two = await open({}, one);
    await two.click("#join-open");
    await join(one, "Ann");
    await shows(two, "#me", /Ann/);
    equal(await two.isVisible("#join-dialog"), false, "the join form has closed");
  },

  async "the bots can be switched on and off"({ open }) {
    const computer = await open();
    const phone = await open({ width: 390, height: 844 });
    for (const page of [computer, phone]) {
      await shows(page, "#bots-title", /^Bots are off$/);
      await shows(page, "#bots-switch", /^Turn on$/);
      equal(await page.locator("#bots tbody tr").count(), 5, "the best bots");
      await page.click("#bots-all");
      await shows(page, "#bots", /Heron\s+Dips\s+£23,976\.00\s+£0\.00/);
      equal(await page.locator("#bots tbody tr").count(), 18, "all bots");
      await page.click("#bots-all");
      equal(await page.locator("#bots tbody tr").count(), 5, "the best bots again");
    }
    await shows(computer, "#all-trades", /Nothing has traded/);

    // Nobody has joined.
    await phone.click("#bots-switch");
    for (const page of [computer, phone]) await shows(page, "#bots-title", /^Bots are on$/);
    await shows(computer, "#all-trades", /\d\d:\d\d:\d\d/, 15000);
    await computer.click("#bots-all"); // the best five may all be ahead
    await computer.waitForSelector("#bots .down", { timeout: 15000 });
    await shows(computer, "#bots", /−£\d/);
    await computer.click("#bots-all");
    const later = await open();
    await shows(later, "#bots-title", /^Bots are on$/);

    await computer.click("#bots-switch");
    for (const page of [computer, phone, later]) await shows(page, "#bots-title", /^Bots are off$/);
    for (const width of [320, 390, 701, 1100, 1101, 1366, 1920]) {
      await phone.setViewportSize({ width, height: 768 });
      equal(await phone.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true, `fits ${width}`);
    }
    equal(await computer.evaluate(() => document.documentElement.scrollHeight <= innerHeight), true, "all fits 1366 x 768");
  },

  async "a stress test shows on every page"({ open }) {
    const computer = await open();
    const phone = await open({ width: 390, height: 844 });
    for (const page of [computer, phone]) {
      await shows(page, "#stress-title", /^Stress test is off$/);
      equal(await page.isVisible("#stress-result"), false, "figures before the first run");
    }
    const size = (page, name) => page.locator("#stress-sizes").getByRole("button", { name, exact: true });
    await size(phone, "100").click();
    for (const page of [computer, phone]) {
      await shows(page, "#stress-title", /^Stress test: 100 traders$/);
      await shows(page, "#stress-left", /^[45]:\d\d left$/);
      await shows(page, "#stress-requests", /[1-9]/);
      await shows(page, "#stress-typical", /\d (µs|ms)/);
      await shows(page, "#all-trades", /\d\d:\d\d:\d\d/);
    }
    equal(await size(computer, "100").getAttribute("aria-pressed"), "true", "the size that is running");
    for (const width of [320, 390, 701, 1100, 1366, 1920]) {
      await phone.setViewportSize({ width, height: 768 });
      equal(await phone.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true, `fits ${width}`);
    }

    // A person can still trade.
    await join(computer, "Ann");
    await go(computer, "TDW");
    await computer.waitForSelector("#chart .price-line", { state: "attached" });
    await computer.fill("#price", "1");
    await computer.fill("#quantity", "1");
    await computer.click("#send");
    await shows(computer, "#result", /waiting/);
    await go(computer, "");
    await size(computer, "Stop").click();
    for (const page of [computer, phone]) {
      await shows(page, "#stress-title", /^Stress test is off$/);
      await shows(page, "#stress-note", /^The end of the last run/);
    }
  },

  async "a page opened later has no trades that never happened"({ open }) {
    const ann = await open();
    await join(ann, "Ann");
    await pressOffer(ann);
    await ann.click("#send");
    await shows(ann, "#result", /Bought/);
    await ann.waitForTimeout(1500);
    // News, but not of a trade.
    await ann.fill("#price", "90");
    await ann.click("#send");
    await shows(ann, "#result", /waiting/);
    const later = await open();
    await go(later, "TDW");
    await shows(later, "#book", /90\.00/);
    await later.waitForTimeout(300);
    equal(await later.evaluate(() => lines[0].length), 1, "points in the small line");
    equal(await later.evaluate(() => chart.points.length), 1, "points in the chart");
    await later.reload();
    await shows(later, "#book", /90\.00/);
    await later.waitForTimeout(300);
    equal(await later.evaluate(() => chart.points.length), 1, "points after a reload");
  },

  async "a press on a moving list still works"({ open }) {
    const ann = await open();
    const bob = await open();
    await join(ann, "Ann");
    await join(bob, "Bob");
    const trade = async (code, quantity) => {
      await go(bob, code);
      await bob.locator("#book .price").nth(1).click();
      await bob.fill("#quantity", quantity);
      await bob.click("#send");
      await shows(bob, "#result", /Bought/);
    };
    const pressDuring = async (target, change) => {
      await target.hover();
      await ann.mouse.down();
      await change();
      await ann.waitForTimeout(300); // time for the page to hear of it
      await ann.mouse.up();
    };
    // Nobody else sells below the market maker, so Bob trades with Ann.
    await go(ann, "MBY");
    await ann.click(".sides .sell");
    await ann.fill("#price", "18.42");
    await ann.fill("#quantity", "9");
    await ann.click("#send");
    await shows(ann, "#result", /waiting/);
    await go(ann, "");
    await pressDuring(ann.locator("#all-orders .cancel"), () => trade("MBY", "4"));
    await shows(ann, "#all-orders", /No orders/);

    await pressDuring(ann.locator("#all-trades a").first(), () => trade("QFP", "1"));
    await shows(ann, "#stock-name", /Marrowby/);
    // What was held back is drawn afterwards.
    await go(ann, "");
    await shows(ann, "#all-trades", /QFP/);

    // The small line in the list of stocks is drawn again with every trade.
    await pressDuring(ann.locator("#grid tr[data-code=LRK] .trend"), () => trade("LRK", "1"));
    await shows(ann, "#stock-name", /Larkspire/);

    // An older list that was held back must not replace a newer one.
    await go(ann, "");
    await ann.evaluate(() => {
      const [list, elsewhere] = [$("all-trades"), $("orders-panel")];
      const event = (kind) => new PointerEvent(kind, { bubbles: true, button: 0 });
      list.dispatchEvent(event("pointerdown"));
      redraw(list, "older");
      list.dispatchEvent(event("pointerup"));
      elsewhere.dispatchEvent(event("pointerdown"));
      redraw(list, "newer");
      elsewhere.dispatchEvent(event("pointerup"));
    });
    await ann.waitForTimeout(300);
    equal(await ann.innerText("#all-trades"), "newer", "the list shown");
  },

  async "a sorted list does not move under a finger"({ open }) {
    const ann = await open({ width: 390, height: 844, touch: true });
    await ann.locator("#grid thead").getByRole("button", { name: "Price", exact: true }).click();
    equal((await codes(ann)).split(" ")[0], "SKM", "the highest price first");
    await ann.waitForTimeout(300);
    const box = await ann.locator("#grid tbody tr").first().boundingBox();
    const finger = await ann.context().newCDPSession(ann);
    const touchPoints = [{ x: box.x + 60, y: box.y + box.height / 2 }];
    await finger.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints });
    await ann.evaluate(() => {
      books[7].last = 9e6;
      showGrid();
    });
    await finger.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
    await shows(ann, "#stock-code", /SKM/);
  },

  async "a busy market can be tried again"({ open }) {
    // Plays the server for the first cancel and the first chart.
    const busy = new Set(["cancel", "chart"]);
    const ann = await open({}, null, (page) =>
      page.routeWebSocket(/\/ws$/, (route) => {
        const server = route.connectToServer();
        route.onMessage((text) => {
          if (busy.delete(JSON.parse(text).type)) {
            route.send(JSON.stringify({ type: "refused", message: "The market is busy. Try again." }));
          } else server.send(text);
        });
      }),
    );
    await join(ann, "Ann");
    await pressOffer(ann);
    await ann.fill("#price", "90");
    await ann.click("#send");
    await shows(ann, "#result", /waiting/);
    await go(ann, "");
    await ann.click("#all-orders .cancel");
    await shows(ann, "#notice", /busy/);
    await ann.click("#all-orders .cancel");
    await shows(ann, "#all-orders", /No orders/);
    equal(await ann.innerText("#notice"), "", "the notice has gone");
    await go(ann, "TDW");
    await shows(ann, "#chart", /starts with the first trade/);
    // Coming back to an account.
    busy.add("resume");
    await ann.reload();
    await shows(ann, "#me", /Ann/);
  },

  async "at home the stress test is last and the introduction is hidden"({ open }) {
    const page = await open();
    for (const id of ["#intro", "#about", "footer"]) equal(await page.isVisible(id), false, `${id} at home`);
    const top = async (id) => (await page.locator(id).boundingBox()).y;
    for (const id of ["#bots-panel", "#orders-panel", "#trades-panel"]) {
      equal((await top("#stress-panel")) > (await top(id)), true, `the stress test is below ${id}`);
    }
  },

  async "a stalled connection is noticed"({ open, server }) {
    const ann = await open();
    await join(ann, "Ann");
    server().kill("SIGSTOP");
    await shows(ann, "#notice", /Connection lost/, 14000);
    server().kill("SIGCONT");
    await shows(ann, "#notice", /^$/, 9000);
    await shows(ann, "#me", /Ann/);
  },
};

const WELCOME = /^You are [A-Z][a-z]+ [A-Z][a-z]+ \d\d, with £10,000 and 20 shares of every stock\./;
const nameOf = async (page) => (await page.innerText("#my-name")).replace(/, worth$/, "");

// The same page on the copy that strangers use.
const publicScenarios = {
  async "a visitor trades after one press"({ open }) {
    const visitor = await open();
    for (const id of ["#stress-panel", "#bots-switch", "#join-dialog"]) equal(await visitor.isVisible(id), false, `${id} in public`);
    await shows(visitor, "#all-orders", /^Start trading to place orders\.$/);
    await shows(visitor, "#all-trades", /\d\d:\d\d:\d\d/, 15000); // the bots are on
    equal(await visitor.innerText("#join-open"), "Start trading", "the button");
    await visitor.click("#join-open");
    await shows(visitor, "#notice", WELCOME);
    await shows(visitor, "#notice", new RegExp(await nameOf(visitor)));
    await shows(visitor, "#notice", /Pick a stock to trade\.$/);
    await pressOffer(visitor);
    await shows(visitor, "#notice", /^$/);
    equal(await visitor.isVisible("#intro"), false, "the introduction on a stock's page");
    await visitor.fill("#price", "150"); // the price may move before the press
    await visitor.click("#send");
    await shows(visitor, "#result", /Bought 10 TDW/);
  },

  async "a visitor gets one account"({ open }) {
    const one = await open();
    const two = await open({}, one);
    await one.dblclick("#join-open", { noWaitAfter: true }).catch(() => {}); // it goes away after the first press
    await shows(one, "#me", /worth/);
    await shows(two, "#me", /worth/);
    const name = await nameOf(one);
    equal(await nameOf(two), name, "the name in the other tab");
    await one.waitForTimeout(500);
    await shows(one, "#notice", WELCOME);
    equal(await nameOf(one), name, "the name afterwards");
    await one.reload();
    await shows(one, "#me", new RegExp(name));
  },

  async "a new market explains itself"({ open, restart }) {
    const visitor = await open();
    await visitor.click("#join-open");
    await shows(visitor, "#me", /worth/);
    await restart();
    await shows(visitor, "#notice", /^A new market has opened, so everyone starts again\.$/, 9000);
    await visitor.click("#join-open");
    await shows(visitor, "#notice", WELCOME);
  },

  async "a full market says so and tries again"({ open, url }) {
    const pages = [];
    for (let count = 0; count < 5; count++) pages.push(await open());
    const late = await pages[0].context().newPage();
    await late.clock.install();
    await late.goto(url);
    await shows(late, "#notice", /^The market is full\. This page tries again every 30 seconds\.$/);
    for (const id of ["#join-open", "#grid-panel", "#bots-panel", "#trades-panel"]) equal(await late.isVisible(id), false, `${id} while full`);
    equal(await late.isVisible("#intro"), true, "the introduction while full");
    await late.clock.runFor(6000); // longer than it waits after a lost connection
    await shows(late, "#notice", /^The market is full/);
    await pages[1].close();
    await late.clock.runFor(31000);
    await shows(late, "#grid", /TDW[^]*?\d\.\d\d/);
    await shows(late, "#notice", /^$/);
    await shows(late, "#bots-title", /^Bots, best first$/);
    equal(await late.isVisible("#join-open"), true, "the button afterwards");
  },

  async "nothing can be pressed without a connection"({ open, server }) {
    const visitor = await open();
    await stopServer(server());
    await shows(visitor, "#notice", /^Connection lost/);
    equal(await visitor.isVisible("#join-open"), false, "the button");
    await visitor.evaluate(() => openJoin()); // as if pressed just before
  },

  async "the public page fits"({ open }) {
    const phone = await open({ width: 390, height: 844 });
    for (const id of ["#intro", "#join-open", "#grid tbody tr:first-child"]) {
      const box = await phone.locator(id).boundingBox();
      equal(box.y + box.height <= 844, true, `${id} shows without scrolling`);
    }
    equal(await phone.getAttribute("#intro a", "href"), "https://github.com/Oprych22/rust-exchange", "the code");
    equal(await phone.locator("#about h3").count(), 3, "questions");
    equal(await phone.getAttribute("footer a", "href"), "https://bromputers.co.uk/", "the footer's link");
    equal(await phone.locator("#bots tbody tr").count(), 5, "the best bots");
    await phone.click("#bots-all");
    equal(await phone.locator("#bots tbody tr").count(), 18, "all bots");
    await go(phone, "TDW");
    await shows(phone, "#stock-trades", /\d\d:\d\d:\d\d/, 15000); // the page has its full height
    // In one step, because each new trade makes the page taller.
    const clear = await phone.evaluate(() => {
      scrollTo(0, document.body.scrollHeight);
      const edge = (selector) => document.querySelector(selector).getBoundingClientRect();
      return edge("footer a").bottom <= edge("#phone-bar").top;
    });
    equal(clear, true, "the footer is clear of the buttons");
    await go(phone, "");
    for (const width of [320, 390, 701, 1101, 1366, 1920]) {
      await phone.setViewportSize({ width, height: 800 });
      equal(await phone.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true, `fits ${width}`);
    }
  },
};

async function run(browser, name, scenario, port, isPublic) {
  let server = await startServer(port, isPublic);
  const tunnel = isPublic && (await startTunnel(port + 100, port));
  const url = `http://127.0.0.1:${isPublic ? port + 100 : port}/`;
  const errors = [];
  const open = async ({ touch = false, ...viewport } = {}, sameBrowserAs, prepare) => {
    const size = { width: 1366, height: 768, ...viewport };
    const context = sameBrowserAs?.context() ?? (await browser.newContext({ viewport: size, hasTouch: touch, isMobile: touch }));
    const page = await context.newPage();
    page.setDefaultTimeout(5000);
    page.on("pageerror", (error) => errors.push(error.message));
    await prepare?.(page);
    await page.goto(url);
    await shows(page, "#grid", /TDW[^]*?\d\.\d\d/); // the prices have arrived
    return page;
  };
  const restart = async () => {
    await stopServer(server);
    server = await startServer(port, isPublic);
  };
  try {
    await scenario({ open, restart, url, server: () => server });
    if (errors.length) throw new Error(`errors on the page: ${errors.join("; ")}`);
    console.log(`ok      ${name}`);
    return true;
  } catch (error) {
    console.log(`FAILED  ${name}\n        ${error.message.split("\n")[0]}`);
    return false;
  } finally {
    if (tunnel) tunnel.close();
    await stopServer(server);
  }
}

(async () => {
  const browser = await chromium.launch({ executablePath: process.env.CHROME ?? "/usr/bin/google-chrome" });
  try {
    const both = [...Object.entries(scenarios), ...Object.entries(publicScenarios)];
    const all = both.map(([name, scenario], place) => run(browser, name, scenario, 18140 + place, name in publicScenarios));
    if (!(await Promise.all(all)).every(Boolean)) process.exitCode = 1;
  } finally {
    await browser.close();
    for (const server of running) server.kill("SIGKILL");
  }
})();
