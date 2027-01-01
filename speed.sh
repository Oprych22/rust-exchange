#!/usr/bin/env bash
# Measures the engine, the market and the whole server, and adds one line per figure to docs/speed-history.csv.
# Run it before and after every speed change and before each merge. Takes about a minute after building.
set -euo pipefail
cd "$(dirname "$0")"

address=127.0.0.1:18133 # not the live server's port
history=docs/speed-history.csv

# The history file itself does not count as a change, or a second run would always be marked.
commit=$(git rev-parse --short HEAD)
[ -z "$(git status --porcelain -- . ":!$history")" ] || commit="$commit+changes"

cargo build --release --workspace --quiet
check_input() { # file, input, start of its SHA-256
  if [[ $(sha256sum "$1") != $3* ]]; then
    echo "$1 is not $2: the generator has changed, so it needs a new name" >&2
    exit 1
  fi
}
target/release/generate 1 1000000 > target/orders.csv
check_input target/orders.csv mixed-1 715d4cf93f82f55b
target/release/generate 1 1000000 busy > target/busy.csv
check_input target/busy.csv busy-1 02c7e370c730fc69

out=$(mktemp -d)
server=
cleanup() {
  [ -z "$server" ] || kill "$server" 2>/dev/null || true
  rm -r "$out"
}
trap cleanup EXIT

[ -f "$history" ] || echo "date,commit,machine,test,input,figure,unit,load" > "$history"
record() { # test, input, figure, unit
  if [ -z "$3" ]; then
    echo "no figure for $1" >&2
    exit 1
  fi
  echo "$(date +%F),$commit,$(hostname),$1,$2,$3,$4,$load" >> "$history"
  printf '%-20s %-28s %12s %s\n' "$1" "$2" "$3" "$4"
}
median() { awk '$1 == "median:" { print $2 }' "$1"; }
figure() { awk -F': ' -v name="$1" '$1 == name { split($2, part, " "); print part[1] }' "$out/web"; }

# One after another on purpose: run together they would slow each other down.
load=$(cut -d' ' -f1 /proc/loadavg)
target/release/time_engine target/orders.csv > "$out/engine"
record engine mixed-1 "$(median "$out/engine")" "commands/s"
target/release/time_engine target/busy.csv > "$out/engine-busy"
record engine busy-1 "$(median "$out/engine-busy")" "commands/s"
target/release/time_market target/orders.csv > "$out/market"
record market mixed-1 "$(median "$out/market")" "requests/s"

# How it grows. Each size is a new program, so that its memory is its own. The middle of three runs.
scale() { # name for the input, then the program's arguments
  local input=$1
  shift
  for _ in 1 2 3; do target/release/time_scale "$@"; done | sort -n | sed -n 2p > "$out/scale"
  record "scale $1" "$input" "$(cut -d' ' -f1 "$out/scale")" ns
  record "memory in use $1" "$input" "$(cut -d' ' -f3 "$out/scale")" MB
}
for traders in 1000 10000 100000; do scale "$traders traders 8 stocks" market $traders 8; done
for stocks in 100 1000; do scale "1000 traders $stocks stocks" market 1000 $stocks; done
scale "10000 traders 5000 stocks" market 10000 5000
for prices in 100 1000 10000; do scale "$prices prices" prices $prices; done

start_server() {
  rm -f "$out/server" # or the last server's "Market open" would be found
  MARKET_ADDR=$address target/release/market-server > "$out/server" &
  server=$!
  for _ in $(seq 50); do
    grep -q "Market open" "$out/server" && break
    sleep 0.1
  done
  # If the port was taken, our server has gone and something else would be measured.
  kill -0 "$server"
}
start_server
target/release/time_web "$address" > "$out/web"
for name in "response median" "response 99th" "response slowest"; do
  record "$name" "10 people" "$(figure "$name")" us
done
record throughput "50 people x 10" "$(figure throughput)" "accepted/s"
record dropped "50 people x 10" "$(figure dropped)" "people in 5 runs"

# A new server, because the people above are still in the old one.
kill "$server"
wait "$server" 2>/dev/null || true
start_server
target/release/time_web "$address" watch 10 100 1000 > "$out/watch"
while read -r _ pages typical _ _ accepted _ dropped _; do
  record "watched response" "${pages%:} pages" "$typical" us
  record "watched throughput" "${pages%:} pages" "$accepted" "accepted/s"
  record "watched dropped" "${pages%:} pages" "$dropped" connections
done < "$out/watch"

echo
grep "one command:" "$out/engine" "$out/engine-busy" | sed "s|$out/||"
grep -h "requests:" "$out/market"
grep "^run" "$out/web"
