;; export.wat — building the export, inlined at build time.
;;
;; The view's and list's canonical-ABI return blocks, the per-node
;; record emitters, and the diff (which of the new tree's nodes
;; changed relative to the last export).

;; A list result in the canonical ABI: a pointer to an 8-byte {ptr, len}
;; descriptor in the module's memory.
(func $make-list (param $buf i32) (param $n i32) (result i32)
  (local $d i32)
  (local.set $d (call $arena-alloc (i32.const 8)))
   (i32.store (local.get $d) (local.get $buf))
   (i32.store (i32.add (local.get $d) (i32.const 4)) (local.get $n))
  (local.get $d)
)

;; The view's return block in the canonical ABI: a pointer to a 16-byte
;; block, the 8-byte list descriptor then the focus option (a discriminant
;; byte, padding, the id). The tuple's flat form is four words, above the
;; ABI's one-result limit, so the whole result is a return pointer.
(func $make-view (param $buf i32) (param $n i32) (param $focus i32) (result i32)
  (local $d i32)
  (local.set $d (call $arena-alloc (i32.const 16)))
   (i32.store (local.get $d) (local.get $buf))
   (i32.store (i32.add (local.get $d) (i32.const 4)) (local.get $n))
   ;; Zeroed first: the arena is reused, and a stale discriminant would read
   ;; as a focus the host applies.
   (i32.store (i32.add (local.get $d) (i32.const 8)) (i32.const 0))
   (i32.store (i32.add (local.get $d) (i32.const 12)) (i32.const 0))
  (if (call $nez (local.get $focus))
    (then
      (i32.store8 (i32.add (local.get $d) (i32.const 8)) (i32.const 1))
      (i32.store (i32.add (local.get $d) (i32.const 12)) (local.get $focus))
    ))
  (local.get $d)
)

;; Copy the node's label bytes into the arena; store the (ptr, len) at the
;; record's string slot (+20/+24). A null or empty label stores (0, 0).
(func $emit-label (param $rec i32) (param $label (ref null $bytes))
  (local $a (ref $bytes))
  (local $len i32)
  (local $i i32)
  (local $dst i32)
  (if (ref.is_null (local.get $label))
    (then)
    (else
      (local.set $a (ref.cast (ref $bytes) (local.get $label)))
      (local.set $len (array.len (local.get $a)))
      (if (i32.eqz (local.get $len))
        (then)
        (else
          (local.set $dst (call $arena-alloc (local.get $len)))
          (block $done
            (loop $lp
              (br_if $done (i32.ge_u (local.get $i) (local.get $len)))
               (i32.store8 (i32.add (local.get $dst) (local.get $i))
                (array.get $bytes (local.get $a) (local.get $i)))
              (local.set $i (i32.add (local.get $i) (i32.const 1)))
              (br $lp)
            ))
        ))
    ))
   (i32.store (i32.add (local.get $rec) (i32.const 20)) (local.get $dst))
   (i32.store (i32.add (local.get $rec) (i32.const 24)) (local.get $len))
)

;; Copy a link's href bytes into the arena; store the (ptr, len) at the
;; record's href slot (+28/+32). A twin of $emit-label, whose slot is
;; +20/+24. A null or empty href stores (0, 0).
(func $emit-href (param $rec i32) (param $href (ref null $bytes))
  (local $a (ref $bytes))
  (local $len i32)
  (local $i i32)
  (local $dst i32)
  (local.set $dst (i32.const 0))
  (local.set $len (i32.const 0))
  (if (ref.is_null (local.get $href))
    (then)
    (else
      (local.set $a (ref.cast (ref $bytes) (local.get $href)))
      (local.set $len (array.len (local.get $a)))
      (if (i32.eqz (local.get $len))
        (then)
        (else
          (local.set $dst (call $arena-alloc (local.get $len)))
          (block $done
            (loop $lp
              (br_if $done (i32.ge_u (local.get $i) (local.get $len)))
              (i32.store8 (i32.add (local.get $dst) (local.get $i))
                (array.get $bytes (local.get $a) (local.get $i)))
              (local.set $i (i32.add (local.get $i) (i32.const 1)))
              (br $lp)
            ))
        ))
    ))
  (i32.store (i32.add (local.get $rec) (i32.const 28)) (local.get $dst))
  (i32.store (i32.add (local.get $rec) (i32.const 32)) (local.get $len))
)

;; A picker's options list, in the canonical ABI: a pointer to a run of
;; 8-byte {ptr, len} string descriptors plus a count, at the record's
;; +20/+24. Each option's label bytes are copied into the arena after the
;; run, and its descriptor points at the copy. A null list (or a null
;; option) writes 0/0.
(func $emit-options (param $rec i32) (param $opts (ref null $opt-list))
  (local $a (ref $opt-list))
  (local $n i32)
  (local $i i32)
  (local $j i32)
  (local $dst i32)
  (local $s (ref null $bytes))
  (local $b (ref $bytes))
  (local $len i32)
  (local $sp i32)
  (local.set $dst (i32.const 0))
  (local.set $n (i32.const 0))
  (if (ref.is_null (local.get $opts))
    (then)
    (else
      (local.set $a (ref.cast (ref $opt-list) (local.get $opts)))
      (local.set $n (array.len (local.get $a)))
      (if (i32.eqz (local.get $n))
        (then)
        (else
          (local.set $dst (call $arena-alloc (i32.mul (local.get $n) (i32.const 8))))
          (block $done
            (loop $lp
              (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
              (local.set $s (array.get $opt-list (local.get $a) (local.get $i)))
              (local.set $len (i32.const 0))
              (local.set $sp (i32.const 0))
              (if (ref.is_null (local.get $s))
                (then)
                (else
                  (local.set $b (ref.cast (ref $bytes) (local.get $s)))
                  (local.set $len (array.len (local.get $b)))
                  (if (i32.eqz (local.get $len))
                    (then)
                    (else
                      (local.set $sp (call $arena-alloc (local.get $len)))
                      (local.set $j (i32.const 0))
                      (block $copy
                        (loop $lp2
                          (br_if $copy (i32.ge_u (local.get $j) (local.get $len)))
                          (i32.store8 (i32.add (local.get $sp) (local.get $j))
                            (array.get $bytes (local.get $b) (local.get $j)))
                          (local.set $j (i32.add (local.get $j) (i32.const 1)))
                          (br $lp2)
                        ))
                    ))
                ))
              (i32.store (i32.add (local.get $dst) (i32.mul (local.get $i) (i32.const 8)))
                (local.get $sp))
              (i32.store (i32.add (i32.add (local.get $dst) (i32.mul (local.get $i) (i32.const 8))) (i32.const 4))
                (local.get $len))
              (local.set $i (i32.add (local.get $i) (i32.const 1)))
              (br $lp)
            ))
        ))
    ))
  (i32.store (i32.add (local.get $rec) (i32.const 20)) (local.get $dst))
  (i32.store (i32.add (local.get $rec) (i32.const 24)) (local.get $n))
)

;; The 64-byte node record for f at rec. Every byte a host reads is
;; written: the tag, both option flags (0 = none), the id and parent words
;; (when flagged), and the per-kind payload. A container's [20..64) is its
;; 18 record fields; a dialog's [20]/[21] its direction and align; a
;; picker's [20..28) its options descriptor, [28..32) its selected index,
;; [32]/[33] its style; an image's [28..36) its width and height; a
;; link's [28..36) its href, its style at [36]/[37]; a button's [28]/[29]
;; its style and [30] its subtle flag.
;; The canonical ABI's padding is never written and never read (see
;; web/glue.js), so no zero-fill.
(func $emit-node (param $rec i32) (param $f (ref $flat))
  (local $kind i32)
  (local $id i32)
  (local $parent i32)
  (local.set $kind (struct.get $flat $kind (local.get $f)))
   (i32.store8 (local.get $rec) (local.get $kind))
  (local.set $id (struct.get $flat $id (local.get $f)))
  (i32.store8 (i32.add (local.get $rec) (i32.const 4)) (call $nez (local.get $id)))
  (if (i32.ne (local.get $id) (i32.const 0))
    (then (i32.store (i32.add (local.get $rec) (i32.const 8)) (local.get $id))))
  (local.set $parent (struct.get $flat $parent (local.get $f)))
  (i32.store8 (i32.add (local.get $rec) (i32.const 12)) (call $nez (local.get $parent)))
  (if (i32.ne (local.get $parent) (i32.const 0))
    (then (i32.store (i32.add (local.get $rec) (i32.const 16)) (local.get $parent))))
  (if (i32.eq (local.get $kind) (i32.const 2))
    (then
       (i32.store8 (i32.add (local.get $rec) (i32.const 20))
        (struct.get $flat $direction (local.get $f)))
       (i32.store8 (i32.add (local.get $rec) (i32.const 21))
        (struct.get $flat $align (local.get $f)))
       (i32.store8 (i32.add (local.get $rec) (i32.const 22))
        (struct.get $flat $positioned (local.get $f)))
       (i32.store (i32.add (local.get $rec) (i32.const 24))
        (struct.get $flat $x (local.get $f)))
       (i32.store (i32.add (local.get $rec) (i32.const 28))
        (struct.get $flat $y (local.get $f)))
       (i32.store (i32.add (local.get $rec) (i32.const 32))
        (struct.get $flat $width (local.get $f)))
       (i32.store (i32.add (local.get $rec) (i32.const 36))
        (struct.get $flat $height (local.get $f)))
       (i32.store (i32.add (local.get $rec) (i32.const 40))
        (struct.get $flat $z (local.get $f)))
       (i32.store (i32.add (local.get $rec) (i32.const 44))
        (struct.get $flat $gap (local.get $f)))
       (i32.store (i32.add (local.get $rec) (i32.const 48))
        (struct.get $flat $padding (local.get $f)))
       (i32.store8 (i32.add (local.get $rec) (i32.const 52))
        (struct.get $flat $stretch (local.get $f)))
       (i32.store8 (i32.add (local.get $rec) (i32.const 53))
        (struct.get $flat $overflow (local.get $f)))
       (i32.store8 (i32.add (local.get $rec) (i32.const 54))
        (struct.get $flat $background (local.get $f)))
       (i32.store8 (i32.add (local.get $rec) (i32.const 55))
        (struct.get $flat $border (local.get $f)))
       (i32.store8 (i32.add (local.get $rec) (i32.const 56))
        (struct.get $flat $radius (local.get $f)))
       (i32.store8 (i32.add (local.get $rec) (i32.const 57))
        (struct.get $flat $shadow (local.get $f)))
       (i32.store8 (i32.add (local.get $rec) (i32.const 58))
        (struct.get $flat $cursor (local.get $f)))
        (i32.store (i32.add (local.get $rec) (i32.const 60))
        (struct.get $flat $columns (local.get $f)))
    )
    (else
      (if (i32.eq (local.get $kind) (i32.const 7))
        (then
          ;; A dialog: direction and align at +20/+21, not a string.
          (i32.store8 (i32.add (local.get $rec) (i32.const 20))
            (struct.get $flat $direction (local.get $f)))
          (i32.store8 (i32.add (local.get $rec) (i32.const 21))
            (struct.get $flat $align (local.get $f)))
        )
        (else
          (if (i32.eq (local.get $kind) (i32.const 6))
            (then
              ;; A picker: the options run at +20/+24, the selected index
              ;; at +28, the style at +32/+33 (not a label).
              (call $emit-options (local.get $rec) (struct.get $flat $options (local.get $f)))
              (i32.store (i32.add (local.get $rec) (i32.const 28))
                (struct.get $flat $selected (local.get $f)))
              (i32.store8 (i32.add (local.get $rec) (i32.const 32))
                (struct.get $flat $color (local.get $f)))
              (i32.store8 (i32.add (local.get $rec) (i32.const 33))
                (struct.get $flat $size (local.get $f)))
            )
            (else
              (call $emit-label (local.get $rec) (struct.get $flat $label (local.get $f)))
              (if (i32.eq (local.get $kind) (i32.const 4))
                (then
                  ;; An image: the width and the height, not the style bytes.
                  (i32.store (i32.add (local.get $rec) (i32.const 28))
                    (struct.get $flat $width (local.get $f)))
                  (i32.store (i32.add (local.get $rec) (i32.const 32))
                    (struct.get $flat $height (local.get $f)))
                )
                (else
                  (if (i32.eq (local.get $kind) (i32.const 5))
                    (then
                      ;; A link: the href at +28/+32 (not the style bytes),
                      ;; the style at +36/+37.
                      (call $emit-href (local.get $rec) (struct.get $flat $href (local.get $f)))
                      (i32.store8 (i32.add (local.get $rec) (i32.const 36))
                        (struct.get $flat $color (local.get $f)))
                      (i32.store8 (i32.add (local.get $rec) (i32.const 37))
                        (struct.get $flat $size (local.get $f)))
                    )
                    (else
                      (i32.store8 (i32.add (local.get $rec) (i32.const 28))
                        (struct.get $flat $color (local.get $f)))
                      (i32.store8 (i32.add (local.get $rec) (i32.const 29))
                        (struct.get $flat $size (local.get $f)))
                      (if (i32.eq (local.get $kind) (i32.const 1))
                        (then
                          ;; A button's subtle flag at +30 (a text or input
                          ;; carries no such byte; the host reads it only for
                          ;; a button).
                          (i32.store8 (i32.add (local.get $rec) (i32.const 30))
                            (struct.get $flat $subtle (local.get $f)))
                        ))
                      (if (i32.eq (local.get $kind) (i32.const 3))
                        (then
                          (i32.store (i32.add (local.get $rec) (i32.const 32))
                            (struct.get $flat $width (local.get $f)))
                        ))
                    ))
                ))
            ))
        ))
    ))
)

;; A 72-byte `changed` mutation carrying f, at rec: the tag byte, the
;; 64-byte node one word in, and the index after it. The tag and the index
;; are the only bytes of this record a host reads besides the node's.
(func $emit-changed (param $rec i32) (param $f (ref $flat))
   (i32.store8 (local.get $rec) (i32.const 0))
  (call $emit-node (i32.add (local.get $rec) (i32.const 4)) (local.get $f))
   (i32.store (i32.add (local.get $rec) (i32.const 68))
    (struct.get $flat $index (local.get $f)))
)

;; A 72-byte `removed` mutation for id, at rec: the tag byte and the id.
(func $emit-removed (param $rec i32) (param $id i32)
   (i32.store8 (local.get $rec) (i32.const 1))
   (i32.store (i32.add (local.get $rec) (i32.const 4)) (local.get $id))
)

;; Whether two labels (null = empty) differ in content.
(func $labels-differ (param $a (ref null $bytes)) (param $b (ref null $bytes)) (result i32)
  (local $na i32)
  (local $nb i32)
  (local $i i32)
  (if (ref.eq (local.get $a) (local.get $b))
    (then (return (i32.const 0))))
  (if (ref.is_null (local.get $a))
    (then (local.set $na (i32.const 0)))
    (else (local.set $na (array.len (ref.cast (ref $bytes) (local.get $a))))))
  (if (ref.is_null (local.get $b))
    (then (local.set $nb (i32.const 0)))
    (else (local.set $nb (array.len (ref.cast (ref $bytes) (local.get $b))))))
  (if (i32.ne (local.get $na) (local.get $nb))
    (then (return (i32.const 1))))
  (if (i32.eqz (local.get $na))
    (then (return (i32.const 0))))
  ;; Past here both labels are non-null and equal-length.
  (block $same
    (loop $lp
      (br_if $same (i32.ge_u (local.get $i) (local.get $na)))
      (if (i32.ne
            (array.get $bytes (ref.cast (ref $bytes) (local.get $a)) (local.get $i))
            (array.get $bytes (ref.cast (ref $bytes) (local.get $b)) (local.get $i)))
        (then (return (i32.const 1))))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br $lp)
    ))
  (i32.const 0)
)

;; Whether two picker option lists differ in content: the same reference
;; (or both null) is equal, a null against a list differs, a length
;; difference differs, and otherwise the options are compared one by one.
(func $options-differ (param $a (ref null $opt-list)) (param $b (ref null $opt-list)) (result i32)
  (local $la (ref null $opt-list))
  (local $lb (ref null $opt-list))
  (local $na i32)
  (local $nb i32)
  (local $i i32)
  (local.set $la (local.get $a))
  (local.set $lb (local.get $b))
  (if (ref.eq (local.get $la) (local.get $lb))
    (then (return (i32.const 0))))
  (if (ref.is_null (local.get $la))
    (then (local.set $na (i32.const 0)))
    (else
      (local.set $na (array.len (ref.cast (ref $opt-list) (local.get $la))))))
  (if (ref.is_null (local.get $lb))
    (then (local.set $nb (i32.const 0)))
    (else
      (local.set $nb (array.len (ref.cast (ref $opt-list) (local.get $lb))))))
  (if (i32.ne (local.get $na) (local.get $nb))
    (then (return (i32.const 1))))
  (block $same
    (loop $lp
      (br_if $same (i32.ge_u (local.get $i) (local.get $na)))
      (if (call $labels-differ
            (array.get $opt-list (ref.cast (ref $opt-list) (local.get $la)) (local.get $i))
            (array.get $opt-list (ref.cast (ref $opt-list) (local.get $lb)) (local.get $i)))
        (then (return (i32.const 1))))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br $lp)
    ))
  (i32.const 0)
)

;; Whether f's record differs from the one with the same id in last.
;; Every field is compared uniformly: the fields a kind does not use
;; are zero (a container's color/size, a leaf's geometry and chrome
;; tokens, an image's direction/align), so the same test holds across
;; kinds; the label, a link's href, and a picker's options are compared
;; after the scalars.
(func $fields-differ (param $f (ref $flat)) (param $r (ref $flat)) (result i32)
  (local $d i32)
  (local.set $d
    (i32.or
      (i32.or
        (i32.or
          (i32.or
            (i32.ne (struct.get $flat $kind (local.get $f)) (struct.get $flat $kind (local.get $r)))
            (i32.ne (struct.get $flat $parent (local.get $f)) (struct.get $flat $parent (local.get $r)))
          )
          (i32.or
            (i32.ne (struct.get $flat $color (local.get $f)) (struct.get $flat $color (local.get $r)))
            (i32.or
              (i32.ne (struct.get $flat $size (local.get $f)) (struct.get $flat $size (local.get $r)))
              (i32.ne (struct.get $flat $direction (local.get $f)) (struct.get $flat $direction (local.get $r)))
            )
          )
        )
        (i32.or
          (i32.or
            (i32.ne (struct.get $flat $align (local.get $f)) (struct.get $flat $align (local.get $r)))
            (i32.ne (struct.get $flat $width (local.get $f)) (struct.get $flat $width (local.get $r)))
          )
          (i32.or
            (i32.ne (struct.get $flat $height (local.get $f)) (struct.get $flat $height (local.get $r)))
            (i32.or
              (i32.ne (struct.get $flat $positioned (local.get $f)) (struct.get $flat $positioned (local.get $r)))
              (i32.ne (struct.get $flat $x (local.get $f)) (struct.get $flat $x (local.get $r)))
            )
          )
        )
      )
      (i32.or
        (i32.or
          (i32.or
            (i32.ne (struct.get $flat $y (local.get $f)) (struct.get $flat $y (local.get $r)))
            (i32.ne (struct.get $flat $z (local.get $f)) (struct.get $flat $z (local.get $r)))
          )
          (i32.or
            (i32.ne (struct.get $flat $gap (local.get $f)) (struct.get $flat $gap (local.get $r)))
            (i32.or
              (i32.ne (struct.get $flat $padding (local.get $f)) (struct.get $flat $padding (local.get $r)))
              (i32.ne (struct.get $flat $stretch (local.get $f)) (struct.get $flat $stretch (local.get $r)))
            )
          )
        )
        (i32.or
          (i32.or
            (i32.ne (struct.get $flat $overflow (local.get $f)) (struct.get $flat $overflow (local.get $r)))
            (i32.or
              (i32.ne (struct.get $flat $background (local.get $f)) (struct.get $flat $background (local.get $r)))
              (i32.ne (struct.get $flat $border (local.get $f)) (struct.get $flat $border (local.get $r)))
            )
          )
          (i32.or
            (i32.ne (struct.get $flat $radius (local.get $f)) (struct.get $flat $radius (local.get $r)))
            (i32.or
              (i32.ne (struct.get $flat $shadow (local.get $f)) (struct.get $flat $shadow (local.get $r)))
              ;; A picker's selection: the options are fixed literals, so
              ;; only the index can differ. A button's subtle flag: the
              ;; other kinds carry 0, so it never false-diffs them.
              (i32.or
                (i32.ne (struct.get $flat $cursor (local.get $f)) (struct.get $flat $cursor (local.get $r)))
                (i32.or
                  (i32.ne (struct.get $flat $selected (local.get $f)) (struct.get $flat $selected (local.get $r)))
                  (i32.ne (struct.get $flat $subtle (local.get $f)) (struct.get $flat $subtle (local.get $r)))
                )
              )
            )
          )
        )
      )
    ))
  (if (call $nez (local.get $d))
    (then (return (i32.const 1))))
  (if (call $labels-differ
        (struct.get $flat $label (local.get $f))
        (struct.get $flat $label (local.get $r)))
    (then (return (i32.const 1))))
  ;; A link's href is its record's second string; the other kinds carry null.
  (if (call $labels-differ
        (struct.get $flat $href (local.get $f))
        (struct.get $flat $href (local.get $r)))
    (then (return (i32.const 1))))
  ;; A picker's options are its string list; the other kinds carry null.
  (if (call $options-differ
        (struct.get $flat $options (local.get $f))
        (struct.get $flat $options (local.get $r)))
    (then (return (i32.const 1))))
  (i32.const 0)
)

;; Whether f is reported `changed`: id'd and, in bootstrap, any;
;; otherwise its record differs from the last export's, or its id is new.
(func $is-changed (param $f (ref $flat)) (param $last (ref null $flats)) (param $first i32) (result i32)
  (local $id i32)
  (local $i i32)
  (local $last-arr (ref $flats))
  (local.set $id (struct.get $flat $id (local.get $f)))
  (if (i32.eqz (local.get $id))
    (then (return (i32.const 0))))
  (if (local.get $first)
    (then (return (i32.const 1))))
  (local.set $last-arr (ref.cast (ref $flats) (local.get $last)))
  (block $found
    (loop $lp
      (br_if $found (i32.ge_u (local.get $i) (array.len (local.get $last-arr))))
      (if (i32.eq
            (struct.get $flat $id (array.get $flats (local.get $last-arr) (local.get $i)))
            (local.get $id))
        (then
          (return (call $fields-differ (local.get $f)
            (ref.cast (ref $flat) (array.get $flats (local.get $last-arr) (local.get $i))))))
        )
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br $lp)
    ))
  (i32.const 1)
)

;; Whether id is among the ids of arr.
(func $present-in (param $arr (ref $flats)) (param $id i32) (result i32)
  (local $i i32)
  (block $found
    (loop $lp
      (br_if $found (i32.ge_u (local.get $i) (array.len (local.get $arr))))
      (if (i32.eq
            (struct.get $flat $id (array.get $flats (local.get $arr) (local.get $i)))
            (local.get $id))
        (then (return (i32.const 1))))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br $lp)
    ))
  (i32.const 0)
)

;; The diff's size: the changed nodes plus the removed ids.
(func $diff-count (param $arr (ref $flats)) (param $last (ref null $flats)) (param $first i32) (result i32)
  (local $i i32)
  (local $n i32)
  (local $last-arr (ref $flats))
  (local $id i32)
  (block $done
    (loop $lp
      (br_if $done (i32.ge_u (local.get $i) (array.len (local.get $arr))))
      (if (call $nez
            (call $is-changed
              (ref.cast (ref $flat) (array.get $flats (local.get $arr) (local.get $i)))
              (local.get $last)
              (local.get $first)))
        (then (local.set $n (i32.add (local.get $n) (i32.const 1)))))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br $lp)
    ))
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
            (then (local.set $n (i32.add (local.get $n) (i32.const 1)))))
          (local.set $i (i32.add (local.get $i) (i32.const 1)))
          (br $lp)
        ))
    ))
  (local.get $n)
)
