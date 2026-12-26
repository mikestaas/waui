;; switcher.wat — the switcher and its string helpers, inlined at build time.
;;
;; The host/producer/demo picker: the host selection from the cached
;; host name, the navigate, and the byte-array helpers the switcher
;; and the title line share. `on-select` and `on-tick` are the
;; all-demos-identical handlers that live here.

;; x != 0. A binary compare: some wasm-tools WAT parsers lack the unary form.
(func $nez (param $x i32) (result i32)
  (i32.ne (local.get $x) (i32.const 0)))

;; Whether the (ptr, len) string in memory equals the literal at (off,
;; litlen) in the data segment.
(func $key-eq (param $ptr i32) (param $len i32) (param $off i32) (param $litlen i32) (result i32)
  (local $i i32)
  (if (i32.ne (local.get $len) (local.get $litlen))
    (then (return (i32.const 0))))
  (block $same
    (loop $lp
      (br_if $same (i32.ge_u (local.get $i) (local.get $len)))
      (if (i32.ne
            (i32.load8_u (i32.add (local.get $ptr) (local.get $i)))
            (i32.load8_u (i32.add (local.get $off) (local.get $i))))
        (then (return (i32.const 0))))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br $lp)
    ))
  (i32.const 1)
)

;; A run of bytes in linear memory (a static literal, or the host's scratch
;; region), as a fresh GC byte array. A copy loop rather than
;; array.init_data, so the source is addressable by offset.
(func $label (param $d i32) (param $len i32) (result (ref $bytes))
  (local $a (ref $bytes))
  (local $i i32)
  (local.set $a (array.new_default $bytes (local.get $len)))
  (block $done
    (loop $lp
      (br_if $done (i32.ge_u (local.get $i) (local.get $len)))
      (array.set $bytes (local.get $a) (local.get $i)
        (i32.load8_u (i32.add (local.get $d) (local.get $i))))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br $lp)
    ))
  (local.get $a)
)

;; The switcher's host selection, from the cached host name: web 0, tui 1,
;; iced 2, else 0. The host is constant for the session.
(func $host-index (result i32)
  (local $name (ref $bytes))
  (local $h i32)
  (if (ref.is_null (global.get $host-name))
    (then (return (i32.const 0))))
  (local.set $name (ref.cast (ref $bytes) (global.get $host-name)))
  (local.set $h (array.len (local.get $name)))
  (if (i32.eq (local.get $h) (i32.const 3))
    (then
      (if (i32.and
            (i32.eq (array.get $bytes (local.get $name) (i32.const 0)) (i32.const 119)) ;; 'w'
            (i32.and
              (i32.eq (array.get $bytes (local.get $name) (i32.const 1)) (i32.const 101)) ;; 'e'
              (i32.eq (array.get $bytes (local.get $name) (i32.const 2)) (i32.const 98)))) ;; 'b'
        (then (return (i32.const 0))))
      (if (i32.and
            (i32.eq (array.get $bytes (local.get $name) (i32.const 0)) (i32.const 116)) ;; 't'
            (i32.and
              (i32.eq (array.get $bytes (local.get $name) (i32.const 1)) (i32.const 117)) ;; 'u'
              (i32.eq (array.get $bytes (local.get $name) (i32.const 2)) (i32.const 105)))) ;; 'i'
        (then (return (i32.const 1))))))
  (if (i32.eq (local.get $h) (i32.const 4))
    (then
      (if (i32.and
            (i32.eq (array.get $bytes (local.get $name) (i32.const 0)) (i32.const 105)) ;; 'i'
            (i32.and
              (i32.eq (array.get $bytes (local.get $name) (i32.const 1)) (i32.const 99)) ;; 'c'
              (i32.and
                (i32.eq (array.get $bytes (local.get $name) (i32.const 2)) (i32.const 101)) ;; 'e'
                (i32.eq (array.get $bytes (local.get $name) (i32.const 3)) (i32.const 100))))) ;; 'd'
        (then (return (i32.const 2))))))
  (i32.const 0)
)

;; A static literal, copied from the data segment into the result arena:
;; returns the arena (ptr, len). The arena dies with the next post, so the
;; copy is the whole free.
(func $sw-copy (param $d i32) (param $len i32) (result i32 i32)
  (local $p i32)
  (local $i i32)
  (local.set $p (call $arena-alloc (local.get $len)))
  (block $done
    (loop $lp
      (br_if $done (i32.ge_u (local.get $i) (local.get $len)))
      (i32.store8 (i32.add (local.get $p) (local.get $i))
        (i32.load8_u (i32.add (local.get $d) (local.get $i))))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br $lp)
    ))
  (local.get $p)
  (local.get $len)
)

;; The switcher's navigate: the three chosen strings into the arena, then the
;; world's `navigate(host, demo, producer)` (the WIT's order).
(func $navigate-switcher
  (call $navigate
    (call $sw-arena-string (i32.const 0) (global.get $switcher-host))
    (call $sw-arena-string (i32.const 2) (global.get $switcher-demo))
    (call $sw-arena-string (i32.const 1) (global.get $switcher-producer)))
)

;; A picker selection: the switcher's three pickers (31 host, 32 producer,
;; 33 demo) each update their selection, then the world's `navigate` (with
;; all three current values, the WIT's host/demo/producer order).
(func (export "on-select") (param $id i32) (param $index i32)
  (if (i32.eq (local.get $id) (i32.const 31))
    (then
      (global.set $switcher-host (local.get $index))
      (call $navigate-switcher)
      (return)))
  (if (i32.eq (local.get $id) (i32.const 32))
    (then
      (global.set $switcher-producer (local.get $index))
      (call $navigate-switcher)
      (return)))
  (if (i32.eq (local.get $id) (i32.const 33))
    (then
      (global.set $switcher-demo (local.get $index))
      (call $navigate-switcher)
      (return)))
)

(func (export "on-tick"))
