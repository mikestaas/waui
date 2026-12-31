;; A stopwatch, in hand-rolled WAT on the WASM GC — the same component as
;; `crates/demo-stopwatch` and `assembly/demo-stopwatch`, same `waui:ui/app`
;; world. See the sibling `demo-counter.wat` for the shared scaffolding:
;; the $flat struct and $flats array (the contract's flat, pre-ordered
;; node list, on the GC heap), the two-page memory (result arena, host
;; scratch, static literals), and the canonical-ABI records.
;;
;; Exercises the world's import side: the component polls `now()` (a host
;; clock) and renders elapsed time; it requests its own refresh —
;; `schedule` at 16ms while running, 0 while paused — so the host wakes it
;; only while running. It also exercises `navigate` (the switcher's pickers)
;; and `on-key` (Escape closes the dialog).
;;
;; Its diff is state-dependent: while running, the readout changes with the
;; clock, so each `changes` reports it; while paused, it reports nothing.
;;
;;   view:     a column (id 1) with the readout (id 2, "N ms", large;
;;             accent while running) and the button (id 3, "start"/pause);
;;             the shared title line's switcher trigger (8) and dialog (30)
;;   on-click: 3 starts or pauses; 8 opens the dialog; 30/34 close it
;;   on-select: 31/32/33 set a switcher selection and navigate
;;   on-key:   Escape closes the open dialog
;;   on-text:  nothing (a stopwatch has no input)
;;   on-tick:  nothing (the reading is recomputed from the clock on demand)
;;   changes:  the changed readout and/or button (the whole tree on first
;;             contact)
;;
;; The elapsed reading is sampled once per export, so one exported list
;; never mixes two clock readings.
;;
;; The shared title line omits itself when the component runs inside a
;; window (the world's `embedded`): the host's window title bar takes its
;; place.
(module
  ;; The world's `host-name`, in raw canonical-ABI form: the guest passes a
  ;; return pointer (an 8-byte {ptr, len} region in the guest's memory); the
  ;; host allocates the name in the guest's memory (through `cabi_realloc`),
  ;; writes the bytes, and stores the descriptor there.
  (import "$root" "host-name" (func $host-name (param $ret-ptr i32)))
  (import "$root" "now" (func $now (result i64)))
  (import "$root" "schedule" (func $schedule (param i64)))
  ;; The world's `embedded`, in raw canonical-ABI form: a single i32 (the
  ;; canonical-ABI bool), no memory involved.
  (import "$root" "embedded" (func $embedded (result i32)))
  ;; The world's `has-page`: a single i32 (the canonical-ABI bool). True on
  ;; the web host and on iced/tui under wasm32, false on native hosts.
  (import "$root" "has-page" (func $has-page (result i32)))
  ;; The world's `navigate(host, demo, producer)`: three (ptr, len) strings in
  ;; the guest's memory; the host navigates (the web host and the iced/tui
  ;; hosts, under wasm32, reload the page; native hosts ignore it).
  (import "$root" "navigate"
    (func $navigate (param i32) (param i32) (param i32)
      (param i32) (param i32) (param i32)))
  (memory (export "memory") 2)
  ;; A label, as UTF-8 bytes on the GC heap. Each byte is held as an i32
  ;; (zero-extended): array.get returns an i32 for i32.store8, and the element
  ;; is mutable so array.set can fill it.
  ;; The shared scaffolding (wat/lib/) is inlined here at build time
  ;; (wat/splice.mjs): the contract types, the session globals, the arena,
  ;; the export builder and diff, the switcher, and the single-page handlers.
  ;; @@INCLUDE lib/types.wat @@
  ;; @@INCLUDE lib/session.wat @@
  ;; @@INCLUDE lib/arena.wat @@
  ;; @@INCLUDE lib/export.wat @@
  ;; @@INCLUDE lib/switcher.wat @@
  ;; @@INCLUDE lib/single-page.wat @@

  ;; ======================================================== the state
  ;; State: the clock reading when the run started (0 = never started), the
  ;; reading held while paused, and the run flag; the last export (the diff's
  ;; reference).
  (global $start (mut i64) (i64.const 0))
  (global $frozen (mut i64) (i64.const 0))
  (global $running (mut i32) (i32.const 0))
  (global $switcher-demo (mut i32) (i32.const 1))

  ;; ======================================================== the strings
  ;; The string literals, from page 1.
  (data $ms (i32.const 65536) " ms")
  (data $start-label (i32.const 65539) "start")
  (data $pause-label (i32.const 65544) "pause")
  (data $wordmark (i32.const 65549) "waui")
  (data $gh-label (i32.const 65553) "GitHub")
  (data $gh-href (i32.const 65559) "https://github.com/mikestaas/waui")
  (data $host-prefix (i32.const 65592) "host: ")
  (data $host-suffix (i32.const 65598) " - stopwatch (wat)")
  ;; The switcher's option strings, from page 1.
  (data $sw-web (i32.const 65616) "web")
  (data $sw-tui (i32.const 65619) "tui")
  (data $sw-iced (i32.const 65622) "iced")
  (data $sw-rust (i32.const 65626) "rust")
  (data $sw-as (i32.const 65630) "as")
  (data $sw-wat (i32.const 65632) "wat")
  (data $sw-counter (i32.const 65635) "counter")
  (data $sw-stopwatch (i32.const 65642) "stopwatch")
  (data $sw-todo (i32.const 65651) "todo")
  (data $sw-desktop (i32.const 65655) "desktop")
  ;; The switcher's static text: the trigger's label (the dialog's title too)
  ;; and the three picker labels.
  (data $sw-switch (i32.const 65662) "switch demo")
  (data $sw-host-label (i32.const 65673) "host")
  (data $sw-producer-label (i32.const 65677) "producer")
  (data $sw-demo-label (i32.const 65685) "demo")
  (data $sw-close (i32.const 65689) "close")
  (data $sw-escape (i32.const 65694) "Escape")
  ;; The switcher's apply button label.
  (data $sw-apply (i32.const 65700) "apply")

  ;; ======================================================== the functions
  ;; The title line's dim label, assembled into a fresh GC byte array: the
  ;; "host: " prefix, the host name (the only variable part), and the
  ;; " - stopwatch (wat)" suffix.
  (func $host-label (param $host (ref $bytes)) (result (ref $bytes))
    (local $p i32)
    (local $h i32)
    (local $t i32)
    (local $a (ref $bytes))
    (local $i i32)
    (local.set $p (i32.const 6))
    (local.set $h (array.len (local.get $host)))
    (local.set $t (i32.add (i32.add (local.get $p) (local.get $h)) (i32.const 18)))
    (local.set $a (array.new_default $bytes (local.get $t)))
    (block $done
      (loop $lp
        (br_if $done (i32.ge_u (local.get $i) (local.get $p)))
        (array.set $bytes (local.get $a) (local.get $i)
          (i32.load8_u (i32.add (i32.const 65592) (local.get $i))))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $lp)
      ))
    (block $done
      (loop $lp
        (br_if $done (i32.ge_u (local.get $i) (i32.add (local.get $p) (local.get $h))))
        (array.set $bytes (local.get $a) (local.get $i)
          (array.get $bytes (local.get $host) (i32.sub (local.get $i) (local.get $p))))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $lp)
      ))
    (block $done
      (loop $lp
        (br_if $done (i32.ge_u (local.get $i) (local.get $t)))
        (array.set $bytes (local.get $a) (local.get $i)
          (i32.load8_u (i32.add (i32.const 65598) (i32.sub (i32.sub (local.get $i) (local.get $p)) (local.get $h)))))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $lp)
      ))
    (local.get $a)
  )
  ;; "N ms" for the elapsed milliseconds, in a fresh GC byte array. The
  ;; magnitude is an unsigned bit pattern; the digit count is a do-while
  ;; (at least one digit: 0 is "0").
  (func $ms-label (param $v i64) (result (ref $bytes))
    (local $t i64)
    (local $count i32)
    (local $arr (ref $bytes))
    (local $i i32)
    (local.set $t (local.get $v))
    (local.set $count (i32.const 0))
    (block $done
      (loop $lp
        (local.set $count (i32.add (local.get $count) (i32.const 1)))
        (local.set $t (i64.div_u (local.get $t) (i64.const 10)))
        (br_if $done (i64.eqz (local.get $t)))
        (br $lp)
      ))
    (local.set $arr (array.new_default $bytes (i32.add (local.get $count) (i32.const 3))))
    ;; The digits, from the tail. Each is 0-9, so the i64 remainder wraps
    ;; back to an i32 exactly.
    (local.set $t (local.get $v))
    (local.set $i (i32.sub (local.get $count) (i32.const 1)))
    (block $done
      (loop $lp
        (br_if $done (i32.lt_s (local.get $i) (i32.const 0)))
        (array.set $bytes (local.get $arr) (local.get $i)
          (i32.add (i32.const 48)
            (i32.wrap_i64 (i64.rem_u (local.get $t) (i64.const 10)))))
        (local.set $t (i64.div_u (local.get $t) (i64.const 10)))
        (local.set $i (i32.sub (local.get $i) (i32.const 1)))
        (br $lp)
      ))
    ;; The " ms" suffix, from the literal.
    (local.set $i (i32.const 0))
    (block $done
      (loop $lp
        (br_if $done (i32.ge_u (local.get $i) (i32.const 3)))
        (array.set $bytes (local.get $arr)
          (i32.add (local.get $count) (local.get $i))
          (i32.load8_u (i32.add (i32.const 65536) (local.get $i))))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $lp)
      ))
    (local.get $arr)
  )
  ;; One of the switcher's chosen option strings, in the arena: the arena
  ;; (ptr, len). picker: 0 host, 1 producer, 2 demo; idx: the 0-based option.
  (func $sw-arena-string (param $picker i32) (param $idx i32) (result i32 i32)
    (if (i32.eq (local.get $picker) (i32.const 0))
      (then
        (if (i32.eq (local.get $idx) (i32.const 0))
          (then (return (call $sw-copy (i32.const 65616) (i32.const 3))))) ;; web
        (if (i32.eq (local.get $idx) (i32.const 1))
          (then (return (call $sw-copy (i32.const 65619) (i32.const 3))))) ;; tui
        (return (call $sw-copy (i32.const 65622) (i32.const 4))))) ;; iced
    (if (i32.eq (local.get $picker) (i32.const 1))
      (then
        (if (i32.eq (local.get $idx) (i32.const 0))
          (then (return (call $sw-copy (i32.const 65626) (i32.const 4))))) ;; rust
        (if (i32.eq (local.get $idx) (i32.const 1))
          (then (return (call $sw-copy (i32.const 65630) (i32.const 2))))) ;; as
        (return (call $sw-copy (i32.const 65632) (i32.const 3))))) ;; wat
    (if (i32.eq (local.get $idx) (i32.const 0))
      (then (return (call $sw-copy (i32.const 65635) (i32.const 7))))) ;; counter
    (if (i32.eq (local.get $idx) (i32.const 1))
      (then (return (call $sw-copy (i32.const 65642) (i32.const 9))))) ;; stopwatch
    (if (i32.eq (local.get $idx) (i32.const 2))
      (then (return (call $sw-copy (i32.const 65651) (i32.const 4))))) ;; todo
    (return (call $sw-copy (i32.const 65655) (i32.const 7))) ;; desktop
  )
  ;; The elapsed milliseconds, as the component currently sees it: while
  ;; running, the clock minus the start (saturating); while paused, the held
  ;; reading. The clock is sampled once.
  (func $elapsed (result i64)
    (local $t i64)
    (if (global.get $running)
      (then
        (if (i64.eqz (global.get $start))
          (then (return (i64.const 0))))
        (local.set $t (call $now))
        (if (i64.lt_s (local.get $t) (global.get $start))
          (then (return (i64.const 0))))
        (return (i64.sub (local.get $t) (global.get $start)))
      )
      (else (return (global.get $frozen)))
    )
    (unreachable)
  )
  ;; The stopwatch's whole export, as a flat, pre-ordered list: the column
  ;; (1), the shared title line (omitted when the host reports `embedded` —
  ;; the window's title bar takes its place), a spacer, the readout (2), the
  ;; button (3), and a spacer.
  (func $build (result (ref $flats))
    (local $arr (ref $flats))
    (local $opts (ref null $opt-list))
    (local $running i32)
    (local $ht i32)
    (local $web i32)
    (local $s i32)
    (local.set $running (global.get $running))
    ;; has-title: the title line is present unless the host runs this
    ;; component inside a window (the world's `embedded`).
    (local.set $ht (i32.eq (call $fetch-embedded) (i32.const 0)))
    ;; The host name, fetched once and cached (constant for the session):
    ;; the switcher's host selection needs it even when embedded.
    (if (ref.is_null (global.get $host-name))
      (then (global.set $host-name (call $fetch-host-name))))
    ;; The switcher's host selection, initialized once to the current host.
    ;; (The producer and demo are static: the WAT build is always "wat", and
    ;; the demo starts on "stopwatch".)
    (if (i32.eqz (global.get $switcher-inited))
      (then
        (global.set $switcher-host (call $host-index))
        (global.set $switcher-inited (i32.const 1))))
    ;; The switcher's trigger renders with the title line, only on a host
    ;; with a page (web, or iced/tui in the browser); a native host has no
    ;; page to navigate to.
    (local.set $web (i32.and (local.get $ht) (call $has-page)))
    ;; The root and the four content nodes, the title line's five when
    ;; present, the trigger and its label on a host with a page, and the
    ;; switcher dialog's thirteen when open.
    (local.set $arr (array.new_default $flats
      (i32.add (i32.add (i32.add (i32.const 5)
        (i32.mul (local.get $ht) (i32.const 5)))
        (i32.mul (local.get $web) (i32.const 2)))
        (i32.mul (global.get $switcher-open) (i32.const 13)))))
    ;; The column, always at slot 0.
    (array.set $flats (local.get $arr) (i32.const 0)
            (struct.new $flat
              (i32.const 2) (i32.const 1) (i32.const 0)
              (i32.const 0) (i32.const 0) (i32.const 1) (i32.const 1)
              (i32.const 0) (i32.const 0)
              (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
              (i32.const 8) (i32.const 0) (i32.const 3) (i32.const 0)
              (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
              (i32.const 0)
              (i32.const 0)
              (ref.null $bytes) (ref.null $bytes) (i32.const 0)
              (ref.null $opt-list) (i32.const 0))
    )
    ;; The title line, at slots 1-4, only when present: the bar row, the
    ;; "waui" wordmark, the host label, and the GitHub link last.
    (if (local.get $ht)
      (then
        (array.set $flats (local.get $arr) (i32.const 1)
                (struct.new $flat
                  (i32.const 2) (i32.const 6) (i32.const 1)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 1)
                  (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 12) (i32.const 16) (i32.const 1) (i32.const 0)
                  (i32.const 2) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0)
                  (i32.const 0)
                  (ref.null $bytes) (ref.null $bytes) (i32.const 0)
                  (ref.null $opt-list) (i32.const 0))
        )
        (array.set $flats (local.get $arr) (i32.const 2)
                (struct.new $flat
                  (i32.const 0) (i32.const 0) (i32.const 6)
                  (i32.const 1) (i32.const 2) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0)
                  (i32.const 0)
                  (call $label (i32.const 65549) (i32.const 4)) (ref.null $bytes) (i32.const 0)
                  (ref.null $opt-list) (i32.const 0))
        )
        (array.set $flats (local.get $arr) (i32.const 3)
                (struct.new $flat
                  (i32.const 0) (i32.const 0) (i32.const 6)
                  (i32.const 5) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0)
                  (i32.const 0)
                  (call $host-label (ref.cast (ref $bytes) (global.get $host-name))) (ref.null $bytes) (i32.const 1)
                  (ref.null $opt-list) (i32.const 0))
        )
        ;; The switcher's trigger (8), on a host with a page: a container
        ;; (the id, the hit area) around an id-less label, with a pointer
        ;; cursor. A click on it opens the switcher dialog; it shifts the
        ;; link that follows.
        (if (local.get $web)
          (then
            (array.set $flats (local.get $arr) (i32.const 4)
                    (struct.new $flat
                      (i32.const 2) (i32.const 8) (i32.const 6)
                      (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 1)
                      (i32.const 0) (i32.const 0)
                      (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                      (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                      (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                      (i32.const 1)
                      (i32.const 0)
                      (ref.null $bytes) (ref.null $bytes) (i32.const 2)
                      (ref.null $opt-list) (i32.const 0))
            )
            ;; The trigger's label: an id-less text, the container's only
            ;; child.
            (array.set $flats (local.get $arr) (i32.const 5)
                    (struct.new $flat
                      (i32.const 0) (i32.const 0) (i32.const 8)
                      (i32.const 5) (i32.const 0) (i32.const 0) (i32.const 0)
                      (i32.const 0) (i32.const 0)
                      (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                      (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                      (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                      (i32.const 0)
                      (i32.const 0)
                      (call $label (i32.const 65662) (i32.const 11)) (ref.null $bytes) (i32.const 0)
                      (ref.null $opt-list) (i32.const 0))
            ))
        )
        ;; The stretch spacer, then the link: the trigger's two slots shift
        ;; both, the spacer takes the link's former slot.
        (array.set $flats (local.get $arr)
          (i32.add (i32.const 4) (i32.mul (i32.const 2) (local.get $web)))
                (struct.new $flat
                  (i32.const 2) (i32.const 0) (i32.const 6)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 1)
                  (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 1) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0)
                  (i32.const 0)
                  (ref.null $bytes) (ref.null $bytes)
                  (i32.add (i32.const 2) (local.get $web))
                  (ref.null $opt-list) (i32.const 0))
        )
        (array.set $flats (local.get $arr)
          (i32.add (i32.const 5) (i32.mul (i32.const 2) (local.get $web)))
                (struct.new $flat
                  (i32.const 5) (i32.const 5) (i32.const 6)
                  (i32.const 1) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0)
                  (i32.const 0)
                  (call $label (i32.const 65553) (i32.const 6)) (call $label (i32.const 65559) (i32.const 33))
                  (i32.add (i32.const 3) (local.get $web))
                  (ref.null $opt-list) (i32.const 0))
        )
      ))
    ;; The content, after the title line: each node's slot and index are
    ;; offset by the title line's presence and the trigger's.
    (local.set $s (i32.add (i32.const 1)
      (i32.add (i32.mul (local.get $ht) (i32.const 5))
        (i32.mul (local.get $web) (i32.const 2)))))
    (array.set $flats (local.get $arr) (local.get $s)
            (struct.new $flat
              (i32.const 2) (i32.const 0) (i32.const 1)
              (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 1)
              (i32.const 0) (i32.const 0)
              (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
              (i32.const 0) (i32.const 0) (i32.const 2) (i32.const 0)
              (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
              (i32.const 0)
              (i32.const 0)
              (ref.null $bytes) (ref.null $bytes) (local.get $ht)
              (ref.null $opt-list) (i32.const 0))
    )
    (local.set $s (i32.add (local.get $s) (i32.const 1)))
    (array.set $flats (local.get $arr) (local.get $s)
            (struct.new $flat
              (i32.const 0) (i32.const 2) (i32.const 1)
              (if (result i32) (local.get $running) (then (i32.const 1)) (else (i32.const 0))) (i32.const 2) (i32.const 0) (i32.const 1)
              (i32.const 0) (i32.const 0)
              (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
              (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
              (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
              (i32.const 0)
              (i32.const 0)
              (call $ms-label (call $elapsed)) (ref.null $bytes) (i32.add (local.get $ht) (i32.const 1))
              (ref.null $opt-list) (i32.const 0))
    )
    (local.set $s (i32.add (local.get $s) (i32.const 1)))
    (array.set $flats (local.get $arr) (local.get $s)
            (struct.new $flat
              (i32.const 1) (i32.const 3) (i32.const 1)
              (if (result i32) (local.get $running) (then (i32.const 4)) (else (i32.const 2))) (i32.const 1) (i32.const 0) (i32.const 1)
              (i32.const 0) (i32.const 0)
              (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
              (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
              (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
              (i32.const 0)
              (i32.const 0)
              (if (result (ref $bytes)) (local.get $running) (then (call $label (i32.const 65544) (i32.const 5))) (else (call $label (i32.const 65539) (i32.const 5)))) (ref.null $bytes) (i32.add (local.get $ht) (i32.const 2))
              (ref.null $opt-list) (i32.const 0))
    )
    (local.set $s (i32.add (local.get $s) (i32.const 1)))
    (array.set $flats (local.get $arr) (local.get $s)
            (struct.new $flat
              (i32.const 2) (i32.const 0) (i32.const 1)
              (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 1)
              (i32.const 0) (i32.const 0)
              (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
              (i32.const 0) (i32.const 0) (i32.const 2) (i32.const 0)
              (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
              (i32.const 0)
              (i32.const 0)
              (ref.null $bytes) (ref.null $bytes) (i32.add (local.get $ht) (i32.const 3))
              (ref.null $opt-list) (i32.const 0))
    )
    (local.set $s (i32.add (local.get $s) (i32.const 1)))
    ;; The switcher dialog (30), when open: a centered column over a backdrop,
    ;; with its title and a three-column grid (35) of its three pickers (each
    ;; under its label). Its id is the backdrop's (a click on it closes); the
    ;; host draws its own close mark.
    (if (global.get $switcher-open)
      (then
        (array.set $flats (local.get $arr) (local.get $s)
                (struct.new $flat
                  (i32.const 7) (i32.const 30) (i32.const 1)
                  (i32.const 0) (i32.const 0) (i32.const 1) (i32.const 1)
                  (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0)
                  (i32.const 0)
                  (ref.null $bytes) (ref.null $bytes) (i32.add (i32.const 4) (local.get $ht))
                  (ref.null $opt-list) (i32.const 0))
        )
        (local.set $s (i32.add (local.get $s) (i32.const 1)))
        ;; The title (accent, large).
        (array.set $flats (local.get $arr) (local.get $s)
                (struct.new $flat
                  (i32.const 0) (i32.const 0) (i32.const 30)
                  (i32.const 1) (i32.const 2) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0)
                  (i32.const 0)
                  (call $label (i32.const 65662) (i32.const 11)) (ref.null $bytes) (i32.const 0)
                  (ref.null $opt-list) (i32.const 0))
        )
        (local.set $s (i32.add (local.get $s) (i32.const 1)))
        ;; The picker grid (35): one column per picker, three across.
        (array.set $flats (local.get $arr) (local.get $s)
                (struct.new $flat
                  (i32.const 2) (i32.const 35) (i32.const 30)
                  (i32.const 0) (i32.const 0) (i32.const 2) (i32.const 1)
                  (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 8) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0)
                  (i32.const 3)
                  (ref.null $bytes) (ref.null $bytes) (i32.const 1)
                  (ref.null $opt-list) (i32.const 0))
        )
        (local.set $s (i32.add (local.get $s) (i32.const 1)))
        ;; The host picker's column (36).
        (array.set $flats (local.get $arr) (local.get $s)
                (struct.new $flat
                  (i32.const 2) (i32.const 36) (i32.const 35)
                  (i32.const 0) (i32.const 0) (i32.const 1) (i32.const 1)
                  (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0)
                  (i32.const 0)
                  (ref.null $bytes) (ref.null $bytes) (i32.const 0)
                  (ref.null $opt-list) (i32.const 0))
        )
        (local.set $s (i32.add (local.get $s) (i32.const 1)))
        ;; The host picker's label (dim, small).
        (array.set $flats (local.get $arr) (local.get $s)
                (struct.new $flat
                  (i32.const 0) (i32.const 0) (i32.const 36)
                  (i32.const 5) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0)
                  (i32.const 0)
                  (call $label (i32.const 65673) (i32.const 4)) (ref.null $bytes) (i32.const 0)
                  (ref.null $opt-list) (i32.const 0))
        )
        (local.set $s (i32.add (local.get $s) (i32.const 1)))
        ;; The host picker (31): web, tui, iced.
        (local.set $opts (array.new_default $opt-list (i32.const 3)))
        (array.set $opt-list (local.get $opts) (i32.const 0) (call $label (i32.const 65616) (i32.const 3))) ;; web
        (array.set $opt-list (local.get $opts) (i32.const 1) (call $label (i32.const 65619) (i32.const 3))) ;; tui
        (array.set $opt-list (local.get $opts) (i32.const 2) (call $label (i32.const 65622) (i32.const 4))) ;; iced
        (array.set $flats (local.get $arr) (local.get $s)
                (struct.new $flat
                  (i32.const 6) (i32.const 31) (i32.const 36)
                  (i32.const 0) (i32.const 1) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0)
                  (i32.const 0)
                  (ref.null $bytes) (ref.null $bytes) (i32.const 1) (local.get $opts) (global.get $switcher-host))
        )
        (local.set $s (i32.add (local.get $s) (i32.const 1)))
        ;; The producer picker's column (37).
        (array.set $flats (local.get $arr) (local.get $s)
                (struct.new $flat
                  (i32.const 2) (i32.const 37) (i32.const 35)
                  (i32.const 0) (i32.const 0) (i32.const 1) (i32.const 1)
                  (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0)
                  (i32.const 0)
                  (ref.null $bytes) (ref.null $bytes) (i32.const 1)
                  (ref.null $opt-list) (i32.const 0))
        )
        (local.set $s (i32.add (local.get $s) (i32.const 1)))
        ;; The producer picker's label (dim, small).
        (array.set $flats (local.get $arr) (local.get $s)
                (struct.new $flat
                  (i32.const 0) (i32.const 0) (i32.const 37)
                  (i32.const 5) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0)
                  (i32.const 0)
                  (call $label (i32.const 65677) (i32.const 8)) (ref.null $bytes) (i32.const 0)
                  (ref.null $opt-list) (i32.const 0))
        )
        (local.set $s (i32.add (local.get $s) (i32.const 1)))
        ;; The producer picker (32): rust, as, wat.
        (local.set $opts (array.new_default $opt-list (i32.const 3)))
        (array.set $opt-list (local.get $opts) (i32.const 0) (call $label (i32.const 65626) (i32.const 4))) ;; rust
        (array.set $opt-list (local.get $opts) (i32.const 1) (call $label (i32.const 65630) (i32.const 2))) ;; as
        (array.set $opt-list (local.get $opts) (i32.const 2) (call $label (i32.const 65632) (i32.const 3))) ;; wat
        (array.set $flats (local.get $arr) (local.get $s)
                (struct.new $flat
                  (i32.const 6) (i32.const 32) (i32.const 37)
                  (i32.const 0) (i32.const 1) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0)
                  (i32.const 0)
                  (ref.null $bytes) (ref.null $bytes) (i32.const 1) (local.get $opts) (global.get $switcher-producer))
        )
        (local.set $s (i32.add (local.get $s) (i32.const 1)))
        ;; The demo picker's column (38).
        (array.set $flats (local.get $arr) (local.get $s)
                (struct.new $flat
                  (i32.const 2) (i32.const 38) (i32.const 35)
                  (i32.const 0) (i32.const 0) (i32.const 1) (i32.const 1)
                  (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0)
                  (i32.const 0)
                  (ref.null $bytes) (ref.null $bytes) (i32.const 2)
                  (ref.null $opt-list) (i32.const 0))
        )
        (local.set $s (i32.add (local.get $s) (i32.const 1)))
        ;; The demo picker's label (dim, small).
        (array.set $flats (local.get $arr) (local.get $s)
                (struct.new $flat
                  (i32.const 0) (i32.const 0) (i32.const 38)
                  (i32.const 5) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0)
                  (i32.const 0)
                  (call $label (i32.const 65685) (i32.const 4)) (ref.null $bytes) (i32.const 0)
                  (ref.null $opt-list) (i32.const 0))
        )
        (local.set $s (i32.add (local.get $s) (i32.const 1)))
        ;; The demo picker (33): counter, stopwatch, todo, desktop.
        (local.set $opts (array.new_default $opt-list (i32.const 4)))
        (array.set $opt-list (local.get $opts) (i32.const 0) (call $label (i32.const 65635) (i32.const 7))) ;; counter
        (array.set $opt-list (local.get $opts) (i32.const 1) (call $label (i32.const 65642) (i32.const 9))) ;; stopwatch
        (array.set $opt-list (local.get $opts) (i32.const 2) (call $label (i32.const 65651) (i32.const 4))) ;; todo
        (array.set $opt-list (local.get $opts) (i32.const 3) (call $label (i32.const 65655) (i32.const 7))) ;; desktop
        (array.set $flats (local.get $arr) (local.get $s)
                (struct.new $flat
                  (i32.const 6) (i32.const 33) (i32.const 38)
                  (i32.const 0) (i32.const 1) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0)
                  (i32.const 0)
                  (ref.null $bytes) (ref.null $bytes) (i32.const 1) (local.get $opts) (global.get $switcher-demo))
        )
        (local.set $s (i32.add (local.get $s) (i32.const 1)))
        ;; The apply button (34): accent, medium.
        (array.set $flats (local.get $arr) (local.get $s)
                (struct.new $flat
                  (i32.const 1) (i32.const 34) (i32.const 30)
                  (i32.const 1) (i32.const 1) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)
                  (i32.const 0)
                  (i32.const 0)
                  (call $label (i32.const 65700) (i32.const 5)) (ref.null $bytes) (i32.const 2)
                  (ref.null $opt-list) (i32.const 0))
        )
        (local.set $s (i32.add (local.get $s) (i32.const 1)))))
    (local.get $arr)
  )
  (func (export "view") (result i32)
    (local $arr (ref $flats))
    (local $n i32)
    (local $buf i32)
    (local $i i32)
    (local.set $arr (call $build))
    (global.set $last (local.get $arr))
    (local.set $n (array.len (local.get $arr)))
    (local.set $buf (call $arena-alloc (i32.mul (local.get $n) (i32.const 64))))
    (block $done
      (loop $lp
        (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
        (call $emit-node
          (i32.add (local.get $buf) (i32.mul (local.get $i) (i32.const 64)))
          (ref.cast (ref $flat) (array.get $flats (local.get $arr) (local.get $i))))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $lp)
      ))
    ;; Directs no focus (the host seeds its own ring).
    (call $make-view (local.get $buf) (local.get $n) (i32.const 0))
  )
  ;; 3 starts or pauses. The switcher's apply button (34) navigates to the
  ;; three current selections. The clock is read once and used for both the
  ;; new start and the frozen reading.
  (func (export "on-click") (param $id i32)
    (local $t i64)
    (if (i32.eq (local.get $id) (i32.const 8))
      (then (global.set $switcher-open (i32.const 1))))
    (if (i32.eq (local.get $id) (i32.const 30))
      (then (global.set $switcher-open (i32.const 0))))
    (if (i32.eq (local.get $id) (i32.const 34))
      (then (call $navigate-switcher)))
    (if (i32.eq (local.get $id) (i32.const 3))
      (then
        (local.set $t (call $now))
        (if (global.get $running)
          (then
            (if (i64.ne (global.get $start) (i64.const 0))
              (then
                (if (i64.lt_s (local.get $t) (global.get $start))
                  (then (global.set $frozen (i64.const 0)))
                  (else (global.set $frozen (i64.sub (local.get $t) (global.get $start)))))
              ))
            (global.set $running (i32.const 0))
          )
          (else
            (global.set $start (local.get $t))
            (global.set $running (i32.const 1))
          ))
        (call $schedule
          (if (result i64) (global.get $running)
            (then (i64.const 16))
            (else (i64.const 0))))
      ))
  )
  ;; No input, so the buffer is unused; it is freed.
  (func (export "on-text") (param $id i32) (param $ptr i32) (param $len i32)
    (drop (call $cabi-realloc (local.get $ptr) (local.get $len) (i32.const 1) (i32.const 0)))
  )
  ;; No input, so a submit is ignored.
  (func (export "on-input-submit") (param $id i32))
  ;; A key: while the switcher dialog is open, Escape closes it. The key name
  ;; is a string in the module's memory (the host allocates it), so it is
  ;; freed.
  (func (export "on-key") (param $ptr i32) (param $len i32)
    (if (global.get $switcher-open)
      (then
        (if (call $key-eq (local.get $ptr) (local.get $len) (i32.const 65694) (i32.const 6))
          (then (global.set $switcher-open (i32.const 0))))))
    (drop (call $cabi-realloc (local.get $ptr) (local.get $len) (i32.const 1) (i32.const 0)))
  )

)
