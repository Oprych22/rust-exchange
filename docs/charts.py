#!/usr/bin/env python3
"""Draws the charts in docs/how-it-got-faster.md from docs/speed-by-version.csv
and docs/speed-market.csv. Run: python3 docs/charts.py

Each chart is made twice, for light and dark pages. Standard library only.
"""
import csv
from pathlib import Path

HERE = Path(__file__).parent
MODES = {
    "light": dict(surface="#ffffff", ink="#191919", quiet="#666666", rule="#e3e3e3", old="#a8a8a8", new="#257de0"),
    "dark": dict(surface="#191919", ink="#efefef", quiet="#9c9c9c", rule="#383838", old="#707070", new="#338ced"),
}
WIDTH, ROW, BAR = 860, 34, 20
with open(HERE / "speed-by-version.csv") as file:
    ROWS = list(csv.DictReader(file))
VERSIONS = [row for row in ROWS if row["kept"] == "yes"]


def text(x, y, words, colour, size=14, anchor="start", weight=400):
    return f'<text x="{x:.1f}" y="{y:.1f}" fill="{colour}" font-size="{size}" text-anchor="{anchor}" font-weight="{weight}">{words}</text>'


def bar(x, y, width, colour):
    """Square where it starts and rounded where it ends."""
    r = min(4, width / 2)
    return (f'<path fill="{colour}" d="M{x:.1f} {y}h{width - r:.1f}q{r} 0 {r} {r}v{BAR - 2 * r}q0 {r} -{r} {r}h-{width - r:.1f}z"/>')


def bars(mode, title, note, panels, rows, label_width):
    """One group of bars per panel, side by side, sharing the row names. A panel is (heading, column, digits)."""
    c = MODES[mode]
    gap, room_for_number = 28, 46
    panel_width = (WIDTH - 20 - label_width - gap * (len(panels) - 1)) / len(panels)
    top, height = 104, 104 + ROW * len(rows) + 14
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {WIDTH} {height}" role="img" aria-label="{title}. {note}" '
           'font-family="system-ui, -apple-system, Segoe UI, Helvetica, Arial, sans-serif">',
           f'<rect width="{WIDTH}" height="{height}" rx="6" fill="{c["surface"]}"/>',
           text(20, 32, title, c["ink"], 18, weight=600), text(20, 54, note, c["quiet"], 13)]
    for index, row in enumerate(rows):
        out.append(text(20, top + index * ROW + 15, row["name"], c["ink"]))
    for number, (heading, column, digits) in enumerate(panels):
        x = 20 + label_width + number * (panel_width + gap)
        most = max(float(row[column]) for row in rows)
        out.append(text(x, top - 18, heading, c["quiet"], 13, weight=600))
        out.append(f'<path stroke="{c["rule"]}" d="M{x - .5:.1f} {top - 6}V{height - 14}"/>')
        for index, row in enumerate(rows):
            value = float(row[column])
            width = value / most * (panel_width - room_for_number)
            y = top + index * ROW
            out.append(bar(x, y, width, c["old"] if index == 0 else c["new"]))
            out.append(text(x + width + 7, y + 15, f"{value:.{digits}f}", c["ink"]))
    return "\n".join(out + ["</svg>"]) + "\n"


def draw(name, *chart):
    for mode in MODES:
        (HERE / "charts").mkdir(exist_ok=True)
        (HERE / "charts" / f"{name}-{mode}.svg").write_text(bars(mode, *chart))


draw("time", "Time for one command", "Nanoseconds, shorter is better. Grey is the first version.",
     [("Mixed orders", "mixed_ns", 0), ("Busy, deep book", "busy_ns", 0)], VERSIONS, 230)
draw("work", "What the processor did for one command", "Busy, deep book. Simulated counts, shorter is better. Each column has its own scale.",
     [("Instructions", "busy_instructions", 0), ("Cache misses", "busy_misses", 1), ("Wrong guesses", "busy_wrong", 1)], VERSIONS, 200)
by_name = {row["version"]: row for row in ROWS}
draw("own-table", "The idea that failed", "Mixed orders, per command. Fewer instructions, but more wrong guesses, so more time. Each column has its own scale.",
     [("Instructions", "mixed_instructions", 0), ("Wrong guesses", "mixed_wrong", 1), ("Nanoseconds", "mixed_ns", 0)],
     [dict(by_name["5"], name="Rust's map"), dict(by_name["own"], name="Our own table"), dict(by_name["6"], name="A list instead")], 150)
with open(HERE / "speed-market.csv") as file:
    draw("market", "The whole market, for one request", "Mixed orders, shorter is better. Grey is the market with the finished engine. Each column has its own scale.",
         [("Nanoseconds", "ns", 0), ("Instructions", "instructions", 0), ("Cache misses", "misses", 1), ("Wrong guesses", "wrong", 1)],
         list(csv.DictReader(file)), 160)
