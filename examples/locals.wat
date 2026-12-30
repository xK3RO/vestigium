;; Two calls of $count, a function that calls itself, and a crash in the second call.
(module
  (func $count (param $times i32) (local $total i32)
    (loop $again
      (local.set $total (i32.add (local.get $total) (local.get $times)))
      (br_if $again (local.tee $times (i32.sub (local.get $times) (i32.const 1)))))
    (if (i32.eq (local.get $total) (i32.const 3))
      (then (unreachable))))
  (func $deep (param $left i32) (local $seen i64)
    (local.set $seen (i64.extend_i32_s (i32.sub (i32.const 0) (local.get $left))))
    (if (local.get $left)
      (then (call $deep (i32.sub (local.get $left) (i32.const 1)))))
    (local.set $seen (i64.const 100)))
  (func (export "_start")
    (call $deep (i32.const 2))
    (call $count (i32.const 3))
    (call $count (i32.const 2))))
