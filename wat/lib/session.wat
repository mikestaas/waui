;; session.wat — the session globals, inlined at build time.
;;
;; State that outlives a single `view`: the last export (the diff's
;; reference), the host name (fetched once), the switcher dialog's state,
;; and the two allocation cursors. The `embedded` flag is single-page only
;; (the desktop doesn't use it) and lives in single-page.wat.
;; The demo's own state globals follow the marker.

(global $last (mut (ref null $flats)) (ref.null $flats))

(global $host-name (mut (ref null $bytes)) (ref.null $bytes))

;; The switcher dialog's state: whether it is open, the host and producer
;; picker selections, and whether the host selection is initialized. The host
;; selection is initialized once from the host name; the producer is static
;; (the WAT build is always "wat"). The demo selection is the demo's own
;; global (it starts on the demo's own name).
(global $switcher-open (mut i32) (i32.const 0))

(global $switcher-host (mut i32) (i32.const 0))

(global $switcher-producer (mut i32) (i32.const 2)) ;; wat

(global $switcher-inited (mut i32) (i32.const 0))

;; The result arena's cursor (8-aligned by construction).
(global $arena (mut i32) (i32.const 0))

;; The host scratch region's cursor (the top 4 KiB of page 0).
(global $scratch (mut i32) (i32.const 61440))
