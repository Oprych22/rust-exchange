#!/usr/bin/env bash
# Counts what the order book, or the whole market, does to a file of orders: instructions, cache misses and wrong branch guesses.
# Usage: ./profile.sh target/busy.csv [market] (make the file with ./speed.sh)
# Counts hardly change from run to run or with the load, so they explain a timing. They do not replace one.
set -euo pipefail
cd "$(dirname "$0")"

# `perf` is blocked on this server, so unpack valgrind into target/. Nothing is installed.
tools=target/tools
if [ ! -x $tools/vg/usr/bin/valgrind ]; then
  mkdir -p $tools
  (cd $tools && apt-get download valgrind && dpkg -x valgrind_*.deb vg)
fi

CARGO_PROFILE_RELEASE_DEBUG=true cargo build --release --quiet --target-dir target/prof
if [ "${2:-book}" = market ]; then
  program=(target/prof/release/time_market "$1" 1) # one run is enough for counts
  # The full names: of two patterns that start with the same wildcard, only the first is counted.
  collect=(--toggle-collect='<exchange::market::Market>::place' --toggle-collect='<exchange::market::Market>::cancel')
else
  program=(target/prof/release/rust-exchange "$1")
  collect=(--toggle-collect='*OrderBook*execute*')
fi
out=target/$(basename "$1").${2:-book}.callgrind
VALGRIND_LIB=$tools/vg/usr/libexec/valgrind $tools/vg/usr/bin/valgrind --tool=callgrind \
  --cache-sim=yes --branch-sim=yes "${collect[@]}" --callgrind-out-file="$out" \
  "${program[@]}" 2>&1 | grep -E 'I +refs|D1 +misses|Mispredicts'
echo "By function: $tools/vg/usr/bin/callgrind_annotate --auto=no --show=Ir,D1mr,Bcm $out"
