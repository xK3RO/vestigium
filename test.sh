#!/bin/bash
# Records each example, lists the changes, and compares them with tests/*.txt.
# Set WASMTIME if your copy isn't in ~/vestigium-try.
cd "$(dirname "$0")" || exit 1
wasmtime="${WASMTIME:-$HOME/vestigium-try/wasmtime}"
plugin=target/wasm32-wasip2/release/vestigium.wasm
traces=$(mktemp -d)
trap 'rm -rf "$traces"' EXIT
failed=0

check() {
  name=$1 address=$2 length=$3
  "$wasmtime" run -R path="$traces/$name" -R bundle "examples/$name.wat" > /dev/null 2>&1
  "$wasmtime" replay -D debugger="$plugin" -D inherit-stdout \
    -D arg="$address" -D arg="$length" "$traces/$name" > "$traces/$name.txt" 2>&1
  # The random value differs in every recording, so hide it.
  if [ "$name" = late ]; then
    sed -E 's/[0-9]{3,}/RANDOM/g' "$traces/$name.txt" > "$traces/hidden"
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
check bank 1024 4
check edge 0 4
check late 64 8
check overrun 65532 4
exit $failed
