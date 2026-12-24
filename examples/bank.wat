;; A bank balance that ends up wrong. The balance is at address 1024.
(module
  (memory (export "memory") 1)
  (data (i32.const 1024) "\64\00\00\00") ;; starts at 100

  (func $deposit (param $amount i32)
    (i32.store (i32.const 1024)
      (i32.add (i32.load (i32.const 1024)) (local.get $amount))))

  (func $withdraw (param $amount i32)
    (i32.store (i32.const 1024)
      (i32.sub (i32.load (i32.const 1024)) (local.get $amount))))

  ;; The note is 16 bytes at address 1008, but this clears 20 bytes,
  ;; so it wipes out the balance too.
  (func $clear_note
    (memory.fill (i32.const 1008) (i32.const 0) (i32.const 20)))

  (func (export "_start")
    (call $deposit (i32.const 50))
    (call $withdraw (i32.const 30))
    (call $clear_note)
    (call $deposit (i32.const 5))))
