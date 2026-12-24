;; Writes back to back, before _start, and right before a crash.
(module
  (memory (export "memory") 1)
  (func $setup
    (i32.store (i32.const 0) (i32.const 1)))
  (start $setup)
  (func $twice
    (i32.store (i32.const 0) (i32.const 2))
    (i32.store (i32.const 0) (i32.const 3))
    (i32.store (i32.const 0) (i32.const 3)))
  (func $crash
    (i32.store8 (i32.const 1) (i32.const 1))
    (unreachable))
  (func (export "_start")
    (call $twice)
    (call $crash)))
