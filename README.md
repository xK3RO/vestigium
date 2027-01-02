# Vestigium

Lists every change to a value in a recorded WebAssembly run.

A normal debugger shows a wrong value but not how it got that way. Vestigium
replays a recording and prints each write to one address: the old value, the
new value, and the function and source line that wrote it.

```
address 1024, 4 bytes
  start  100
  #1  100 -> 150  by deposit (offset 0x44)
  #2  150 -> 120  by withdraw (offset 0x56)
  #3  120 -> 0  by clear_note (offset 0x63)
  #4  0 -> 5  by deposit (offset 0x44)
  end    5
writes: 4
```

Here `clear_note` should never touch the balance, so that is the bug.

## What works today

- Memory addresses in the program's first memory
- Global variables by name, and their fields and array items, for programs
  compiled with debug info
- WebAssembly globals, by name or number
- A function's local variables and arguments, through all of its calls. With
  optimization, the compiler may not keep them in memory, and then Vestigium says so.
- A function's WebAssembly locals, by name or number
- Writes by the program, with the function name and bytecode offset
- Source lines, for programs compiled with debug info (`-g`). Tried with Rust
  and C.
- Changes made by the host, such as random bytes. Several host writes in a
  row show up as one change.
- A timeline page with a chart and a table, in `viewer/`

## Run it

You need Rust, and a development build of Wasmtime (53.0.0-dev), because
replay isn't in a release as of December 24, 2026.

```
rustup target add wasm32-wasip2
cargo build --release
wasmtime run -R path=bank-trace -R bundle examples/bank.wat
wasmtime replay -D debugger=target/wasm32-wasip2/release/vestigium.wasm \
  -D inherit-stdout -D arg=1024 bank-trace
```

The first `-D arg` is the address. A second one sets the length in bytes,
which is 4 if you leave it out.

With a Rust or C program, compile it with `-g`. Then you can see source lines,
and give a global variable's name instead of an address:

```
rustup target add wasm32-wasip1
rustc --edition 2024 --target wasm32-wasip1 -g examples/score.rs
wasmtime run -R path=score-trace -R bundle score.wasm
wasmtime replay -D debugger=target/wasm32-wasip2/release/vestigium.wasm \
  -D inherit-stdout -D arg=SCORE score-trace
```

It watches the whole variable. To watch one part of it, use a path like
`-D 'arg=SHOP.shelves[1].stock'`, as in `examples/shop.rs`. Each write ends like this:

```
  #2  105 -> 20  by score::add_bonus at /home/me/vestigium/examples/score.rs:15 (offset 0x667)
```

A Rust enum can hold different fields in each variant. Name the variant first, like
`ORDER.Paid.cents` or `ORDER.Waiting.0` in `examples/order.rs`. All variants share one place
in memory, so you also see what the others put there. `ORDER.tag` is the number that says
which variant it is, and its name. For an enum like `Option<&T>` that is the pointer, and 0 means `None`.

WebAssembly has its own globals too, outside memory. C and Rust programs keep
their stack pointer in one. Watch those with `global:` and a name or a number,
like `-D arg=global:__stack_pointer` or `-D arg=global:0`.

Each function also has WebAssembly locals, which hold its arguments and other
values. Watch one with `local:`, the function, and the local's name or number.
The arguments come first, so `-D arg=local:score::add_bonus:0` is the first
argument of `score::add_bonus`. The history shows where each call starts:

```
  start  3
  #1  3 -> 2  by count (offset 0x39)
  #2  2 -> 1  by count (offset 0x39)
  a new call starts with 2
```

In a C or Rust program compiled with `-g`, use the name of a variable in the
source. This is `-D arg=local:cart::checkout:total` for `examples/cart.rs`, where
`checkout` calls itself once:

```
  #3  30 -> 42  by cart::checkout at /home/me/vestigium/examples/cart.rs:12 (offset 0x618)
  a new call starts with 0
  ...
  back in an earlier call, at 42
  #7  42 -> 57  by cart::checkout at /home/me/vestigium/examples/cart.rs:15 (offset 0x5f5)
  #8  57 -> 47  by cart::take_discount at /home/me/vestigium/examples/cart.rs:5 (offset 0x4a4)
```

It also sees changes made through a reference, like the one in `take_discount`. A
new call starts with whatever was in that memory before. A call that ends with an
exception isn't noticed yet. If a function has two
variables with the same name, add the line, like `total@10`.

If a name isn't found, Vestigium suggests close ones, or lists the function's variables.

The value of a plain enum is shown with its name, as in `examples/door.rs`:

```
  #2  Locked (2) -> Open (1)  by door::push at /home/me/vestigium/examples/door.rs:24 (offset 0x60a)
```

Numbers are shown as the variable's type says, so they can be negative or have
decimals. With an address, whole numbers are never negative. Add `-D arg=signed`
or `-D arg=float` to change that.

For a value that changes a lot, add `-D arg=summary`. Instead of every write, it
shows how often each place wrote the value, and its first and last write:

```
writes: 4
  2 by deposit (offset 0x44), #1 to #4
  1 by withdraw (offset 0x56), #2
  1 by clear_note (offset 0x63), #3
```

Add `-D arg=json` at the end to get the history as one line of JSON, for other
programs to read. Each value is a list of bytes. For an enum, `names` has the name of each
number, where a negative number is written without its sign, so -1 in one byte is 255.

A program that writes the value many times takes a while: 20,000 writes took
about 6 seconds in one test on Linux. Most of that is Wasmtime switching
between threads. On Linux, putting `taskset -c 0` in front of
`wasmtime replay` keeps them on one processor core, and the same test took 0.6
seconds.

## See the timeline

Save that output to a file, then open `viewer/timeline.html` in a browser and
choose the file:

```
wasmtime replay -D debugger=target/wasm32-wasip2/release/vestigium.wasm \
  -D inherit-stdout -D arg=1024 -D arg=json bank-trace > bank.json
```

Click a point on the chart to see which write it was. Nothing is uploaded, and
the page works offline. With more than 500 writes the chart is only a line,
but the table still lists them all.

`./test.sh` runs the unit tests and checks the examples. It looks for Wasmtime in `~/vestigium-try`,
or wherever `WASMTIME` points. `node --test tests/*.js` checks how the timeline
page reads a history, and needs Node.js.

## How it works

Vestigium is a Wasmtime debugger plugin. It sets a watchpoint on the address,
which stops the program just before each write. Wasmtime says which bytes will
be written, so it works out the new value from those. When Wasmtime can't say,
as with a memory copy, it steps over the write and reads the new value, which
is slower. Watchpoints don't see writes by the host, so it also
checks whether the value moved between stops.

Globals have no watchpoints. But a module changes one only with a `global.set`
instruction that names it, so Vestigium finds all of those and puts a
breakpoint on each. Locals work the same way, with one more breakpoint where the
function starts. The new value is on top of the stack just before it is written.

A local variable from the source is in memory, but each call has its own copy.
The debug info says how far it is from the start of the call's frame, and which
WebAssembly local holds that start. Vestigium moves its watchpoint when a call
sets that local, and moves it back when the call ends.

## Earlier work

- [Wasmtime](https://github.com/bytecodealliance/wasmtime) does the recording,
  replay and watchpoints. `wit/` is copied from it.
- [Pernosco](https://pernos.co) explores the history of values in recordings
  of native programs.
- [MoonWalk](https://github.com/wangzh12023/moonwalk) explains why a value is
  what it is in MoonBit programs.

## License

Apache 2.0 with LLVM exceptions, the same as Wasmtime.
