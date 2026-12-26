;; arena.wat — allocation, inlined at build time.
;;
;; The result arena's bump allocator, the canonical-ABI realloc the
;; host calls into the demo's memory, and the two post functions the
;; host calls after consuming a result (they reset the arena).

;; Bump-allocate n bytes, 8-aligned, from the result arena.
(func $arena-alloc (param $n i32) (result i32)
  (local $p i32)
  (local.set $p (global.get $arena))
  (global.set $arena
    (i32.and
      (i32.add (i32.add (global.get $arena) (local.get $n)) (i32.const 7))
      (i32.const -8)))
  (local.get $p)
)

;; The canonical-ABI post functions: the host calls one after consuming a
;; list result. Every byte of a result comes from the arena, so one reset
;; of the cursor is the whole free.
(func (export "cabi_post_view") (param $desc i32)
  (global.set $arena (i32.const 0))
)

(func (export "cabi_post_changes") (param $desc i32)
  (global.set $arena (i32.const 0))
)

;; Round n up to a (power-of-two) alignment.
(func $round-up (param $n i32) (param $a i32) (result i32)
  (local $m i32)
  (local.set $m (i32.sub (local.get $a) (i32.const 1)))
  (i32.and (i32.add (local.get $n) (local.get $m)) (i32.xor (local.get $m) (i32.const -1)))
)

;; The canonical ABI's cabi_realloc: a buffer in the module's own memory,
;; for a string parameter. The parameter order is the canonical ABI's:
;; (old_ptr, old_len, align, new_len) — the align comes before the new
;; length (a fresh alloc is (0, 0, align, len); a free is (ptr, len,
;; align, 0)); the hosts call it in that order. A bump over the scratch
;; region: one buffer is live at a time (the host allocates, the callee
;; frees), so a free returns the region to its base. A buffer past the
;; region traps.
(func $cabi-realloc (export "cabi_realloc")
  (param $old-ptr i32) (param $old-len i32) (param $align i32) (param $new-len i32)
  (result i32)
  (local $a i32)
  (local $p i32)
  (local $sz i32)
  (local $base i32)
  (local $end i32)
  (local.set $base (i32.const 61440))
  (local.set $end (i32.const 65536))
  (local.set $a (if (result i32) (i32.gt_s (local.get $align) (i32.const 0))
    (then (local.get $align))
    (else (i32.const 1))))
  (if (i32.le_s (local.get $new-len) (i32.const 0))
    (then
      (global.set $scratch (local.get $base))
      (return (i32.const 0))
    ))
  (if (i32.and
        (i32.ge_s (local.get $old-ptr) (local.get $base))
        (i32.and
          (i32.lt_s (local.get $old-ptr) (local.get $end))
          (i32.eq
            (i32.add (local.get $old-ptr) (call $round-up (local.get $old-len) (local.get $a)))
            (global.get $scratch))))
    (then
      (local.set $sz (call $round-up (local.get $new-len) (local.get $a)))
      (if (i32.gt_s (i32.add (local.get $old-ptr) (local.get $sz)) (local.get $end))
        (then (unreachable)))
      (global.set $scratch (i32.add (local.get $old-ptr) (local.get $sz)))
      (return (local.get $old-ptr))
    ))
  (local.set $p (call $round-up (global.get $scratch) (local.get $a)))
  (local.set $sz (call $round-up (local.get $new-len) (local.get $a)))
  (if (i32.gt_s (i32.add (local.get $p) (local.get $sz)) (local.get $end))
    (then (unreachable)))
  (global.set $scratch (i32.add (local.get $p) (local.get $sz)))
  (local.get $p)
)
