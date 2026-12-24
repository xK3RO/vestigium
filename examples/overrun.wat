;; A fill that runs past the end of memory. It crashes and writes nothing.
(module
  (memory (export "memory") 1)
  (func $overrun (export "_start")
    (memory.fill (i32.const 65532) (i32.const 1) (i32.const 8))))
