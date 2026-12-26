;; Writes that only cover part of the watched bytes, at the end of memory.
;; The last one doesn't fit in the memory, so it crashes and writes nothing.
(module
  (memory (export "memory") 1)
  (func $before
    (i64.store (i32.const 65526) (i64.const 0x1122334455667788)))
  (func $middle
    (i32.store8 (i32.const 65534) (i32.const 0x99)))
  (func $copy
    (memory.copy (i32.const 65533) (i32.const 65528) (i32.const 2)))
  (func $fill
    (memory.fill (i32.const 65530) (i32.const 7) (i32.const 3)))
  (func $wide
    (v128.store (i32.const 65520) (v128.const i8x16 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16)))
  (func $past_the_end
    (i32.store (i32.const 65533) (i32.const 5)))
  (func (export "_start")
    (call $before)
    (call $middle)
    (call $copy)
    (call $fill)
    (call $wide)
    (call $past_the_end)))
