;; Shows how many commands have finished. Build: wat2wasm plugin.wat
;; Grant it in config.toml:  [plugins.grants]  counter = ["status", "commands"]
(module
  (import "aether" "set_status" (func $set_status (param i32 i32) (result i32)))
  (memory (export "memory") 1)
  (global $count (mut i32) (i32.const 0))
  ;; Text is built backwards, ending at offset 64.
  (data (i32.const 55) " commands")

  (func (export "aether_abi") (result i32) (i32.const 1))

  ;; Events are small and handled at once, so one fixed buffer is enough.
  (func (export "aether_alloc") (param $len i32) (result i32)
    (if (i32.gt_u (local.get $len) (i32.const 60000)) (then unreachable))
    (i32.const 1024))

  (func (export "aether_event") (param $kind i32) (param $ptr i32) (param $len i32)
    (if (i32.eq (local.get $kind) (i32.const 1))
      (then (global.set $count (i32.add (global.get $count) (i32.const 1)))))
    (call $show))

  (func $show
    (local $n i32) (local $at i32)
    (local.set $n (global.get $count))
    (local.set $at (i32.const 55))
    (loop $digits
      (local.set $at (i32.sub (local.get $at) (i32.const 1)))
      (i32.store8 (local.get $at)
        (i32.add (i32.const 48) (i32.rem_u (local.get $n) (i32.const 10))))
      (local.set $n (i32.div_u (local.get $n) (i32.const 10)))
      (br_if $digits (local.get $n)))
    (drop (call $set_status (local.get $at) (i32.sub (i32.const 64) (local.get $at))))))
