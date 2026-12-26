;; single-page.wat — the single-page demos' host fetch and event handlers.
;;
;; Spliced by the three single-page demos only. The desktop keeps its
;; own versions of these (its windowing handlers, its scratch-based
;; host-name fetch) and does not splice this file. The `embedded` global
;; lives here too: it is single-page only (the desktop doesn't use it).

;; The `embedded` flag: -1 until fetched, then the host's constant 0/1
;; answer for the session.
(global $embedded (mut i32) (i32.const -1))

;; The host's name, fetched once from `host-name` and retained: the guest
;; passes an 8-byte descriptor (from the result arena); the host allocates
;; the name in the guest's scratch (through `cabi_realloc`), writes the
;; bytes, and stores the {ptr, len} descriptor. The guest copies the name
;; into a GC byte array and frees the scratch (a free returns it to base).
(func $fetch-host-name (result (ref $bytes))
  (local $desc i32)
  (local $ptr i32)
  (local $len i32)
  (local $name (ref $bytes))
  (local.set $desc (call $arena-alloc (i32.const 8)))
  (call $host-name (local.get $desc))
  (local.set $ptr (i32.load (local.get $desc)))
  (local.set $len (i32.load (i32.add (local.get $desc) (i32.const 4))))
  (local.set $name (call $label (local.get $ptr) (local.get $len)))
  (drop (call $cabi-realloc (local.get $ptr) (local.get $len) (i32.const 1) (i32.const 0)))
  (local.get $name)
)

;; The world's `embedded`, fetched once and retained: a single i32, so no
;; memory is involved. The -1 sentinel stands for "not yet fetched"; the
;; host's answer (0 or 1) is constant for the session.
(func $fetch-embedded (result i32)
  (if (i32.eq (global.get $embedded) (i32.const -1))
    (then (global.set $embedded (call $embedded))))
  (global.get $embedded)
)

(func (export "changes") (result i32)
  (local $arr (ref $flats))
  (local $last (ref null $flats))
  (local $last-arr (ref $flats))
  (local $first i32)
  (local $n i32)
  (local $buf i32)
  (local $off i32)
  (local $i i32)
  (local $id i32)
  (local $f (ref $flat))
  (local.set $arr (call $build))
  (local.set $last (global.get $last))
  (local.set $first (call $nez (ref.is_null (local.get $last))))
  (global.set $last (local.get $arr))
  (local.set $n (call $diff-count (local.get $arr) (local.get $last) (local.get $first)))
  (if (i32.eqz (local.get $n))
    (then (return (call $make-list (i32.const 0) (i32.const 0)))))
  (local.set $buf (call $arena-alloc (i32.mul (local.get $n) (i32.const 72))))
  ;; The changed nodes, in the new tree's pre-order.
  (block $done
    (loop $lp
      (br_if $done (i32.ge_u (local.get $i) (array.len (local.get $arr))))
      (local.set $f (ref.cast (ref $flat) (array.get $flats (local.get $arr) (local.get $i))))
      (if (call $nez (call $is-changed (local.get $f) (local.get $last) (local.get $first)))
        (then
          (call $emit-changed
            (i32.add (local.get $buf) (i32.mul (local.get $off) (i32.const 72)))
            (local.get $f))
          (local.set $off (i32.add (local.get $off) (i32.const 1)))
        ))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br $lp)
    ))
  ;; The removed ids, in the last export's pre-order. The changed loop
  ;; left $i at the new tree's length; the last tree can be a different
  ;; size, so start over.
  (if (i32.eqz (local.get $first))
    (then
      (local.set $last-arr (ref.cast (ref $flats) (local.get $last)))
      (local.set $i (i32.const 0))
      (block $done
        (loop $lp
          (br_if $done (i32.ge_u (local.get $i) (array.len (local.get $last-arr))))
          (local.set $id (struct.get $flat $id (array.get $flats (local.get $last-arr) (local.get $i))))
          (if (i32.and
                (call $nez (local.get $id))
                (i32.eqz (call $present-in (local.get $arr) (local.get $id))))
            (then
              (call $emit-removed
                (i32.add (local.get $buf) (i32.mul (local.get $off) (i32.const 72)))
                (local.get $id))
              (local.set $off (i32.add (local.get $off) (i32.const 1)))
            ))
          (local.set $i (i32.add (local.get $i) (i32.const 1)))
          (br $lp)
        ))
    ))
  (call $make-list (local.get $buf) (local.get $n))
)

;; A double-click on the switcher trigger (8) opens its dialog, as a single
;; click does (the web host synthesizes a double-click for enter and space on
;; the trigger).
(func (export "on-double-click") (param $id i32)
  (if (i32.eq (local.get $id) (i32.const 8))
    (then (global.set $switcher-open (i32.const 1))))
)

;; The demo opens no windows, so a window close is ignored.
(func (export "on-window-close") (param $window i32))

;; The pointer events (the `app` world): this demo manages no
;; pointer-driven UI, so all three are ignored.
(func (export "on-pointer-down") (param $id i32) (param $x i32) (param $y i32))

(func (export "on-pointer-move") (param $x i32) (param $y i32))

(func (export "on-pointer-up") (param $x i32) (param $y i32))
