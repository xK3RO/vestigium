#!/bin/bash
# Records each example, lists the changes, and compares them with tests/*.txt.
# Set WASMTIME if your copy isn't in ~/vestigium-try.
cd "$(dirname "$0")" || exit 1
wasmtime="${WASMTIME:-$HOME/vestigium-try/wasmtime}"
plugin=target/wasm32-wasip2/release/vestigium.wasm
traces=$(mktemp -d)
here=$(pwd -P)
trap 'rm -rf "$traces"' EXIT
failed=0

check() {
  name=$1 address=$2 length=$3
  "$wasmtime" run -R path="$traces/$name" -R bundle "examples/$name.wat" > /dev/null 2>&1
  replay_and_compare "$address" "$length"
}

# Like check, but for a variable in a Rust program that can print its own address.
check_rust() {
  name=$1 variable=$2
  rustc --edition 2024 --target wasm32-wasip1 -g "$here/examples/$name.rs" \
    -o "$traces/$name.wasm" || exit 1
  address=$("$wasmtime" run -R path="$traces/$name" -R bundle "$traces/$name.wasm")
  replay_and_compare "$variable"
}

replay_and_compare() {
  "$wasmtime" replay -D debugger="$plugin" -D inherit-stdout \
    -D arg="$1" ${2:+-D arg="$2"} "$traces/$name" > "$traces/$name.txt" 2>&1
  # The random value differs in every recording, so hide it.
  if [ "$name" = late ]; then
    sed -E 's/[0-9]{3,}/RANDOM/g' "$traces/$name.txt" > "$traces/hidden"
    mv "$traces/hidden" "$traces/$name.txt"
  fi
  # Addresses, offsets and folders depend on the compiler and the computer.
  if [ -f "examples/$name.rs" ]; then
    sed -E -e "s|$here/||" -e "s/${address:-no address}/ADDRESS/" -e 's/^address [0-9]+/address ADDRESS/' -e 's/offset 0x[0-9a-f]+/offset HIDDEN/' \
      "$traces/$name.txt" | grep -v '^ADDRESS$' > "$traces/hidden"
    mv "$traces/hidden" "$traces/$name.txt"
  fi
  if diff "tests/$name.txt" "$traces/$name.txt"; then
    echo "ok    $name"
  else
    echo "FAIL  $name"
    failed=1
  fi
}

cargo build --release || exit 1
# The unit tests are plain code, so they run on this computer and not in Wasm.
cargo test --quiet --target "$(rustc --print host-tuple)" || exit 1
check bank 1024 4
check edge 0 4
check late 64 8
check overrun 65532 4
check partial 65532 4
check globals global:lives signed
check locals local:deep:seen signed
check_rust score SCORE
check_rust shop "SHOP.shelves[1].stock"
check_rust room DEGREES
check_rust order "ORDER.Paid.cents"
check_rust door DOOR
check_rust cart local:cart::checkout:total

# The number that says which variant an enum is has names too.
"$wasmtime" replay -D debugger="$plugin" -D inherit-stdout \
  -D arg=ORDER.tag "$traces/order" > "$traces/tag.txt" 2>&1
if grep -q "#2  Paid (2) -> Waiting (1)  by order::wait" "$traces/tag.txt"; then
  echo "ok    tag"
else
  echo "FAIL  tag"
  failed=1
fi

# A wrong name gets a suggestion.
"$wasmtime" replay -D debugger="$plugin" -D inherit-stdout \
  -D arg=local:chekout:total "$traces/cart" > "$traces/typo.txt" 2>&1
if grep -q "Did you mean cart::checkout?" "$traces/typo.txt"; then
  echo "ok    typo"
else
  echo "FAIL  typo"
  failed=1
fi

# A summary counts the writes of each place.
"$wasmtime" replay -D debugger="$plugin" -D inherit-stdout \
  -D arg=1024 -D arg=summary "$traces/bank" > "$traces/summary.txt" 2>&1
if diff tests/summary.txt "$traces/summary.txt"; then
  echo "ok    summary"
else
  echo "FAIL  summary"
  failed=1
fi

# The JSON has to be valid, and hold the same history as the text.
"$wasmtime" replay -D debugger="$plugin" -D inherit-stdout \
  -D arg=0 -D arg=json "$traces/edge" 2> /dev/null > "$traces/edge.json"
if diff tests/edge.json "$traces/edge.json" && python3 -m json.tool "$traces/edge.json" > /dev/null; then
  echo "ok    json"
else
  echo "FAIL  json"
  failed=1
fi
exit $failed
