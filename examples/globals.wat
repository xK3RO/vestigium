;; Changes a global before _start, twice in a row, in a loop, and right before a crash.
(module
  (global $lives (export "lives") (mut i32) (i32.const 3))
  (global $other (mut i32) (i32.const 0))
  (global $speed (mut f64) (f64.const 1.5))
  (func $setup
    (global.set $lives (i32.const 5)))
  (start $setup)
  (func $twice
    ;; both values are ready, so the two writes are next to each other
    i32.const 4
    i32.const 4
    global.set $lives
    global.set $lives)
  (func $hit (param $times i32)
    (loop $again
      (global.set $lives (i32.sub (global.get $lives) (i32.const 3)))
      (global.set $other (i32.const 9))
      (br_if $again (local.tee $times (i32.sub (local.get $times) (i32.const 1))))))
  (func $crash
    (global.set $speed (f64.const -0.25))
    (global.set $lives (i32.const 7))
    (unreachable))
  (func (export "_start")
    (call $twice)
    (call $hit (i32.const 2))
    (call $crash)))
