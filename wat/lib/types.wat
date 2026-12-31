;; types.wat — the contract types, inlined at build time.
;;
;; The GC heap's shapes: a label as a mutable byte array, a picker's
;; option labels, one node of the export as a flat record plus its
;; label, and the tree (a flat, pre-ordered list of nodes). All four
;; demos share them; the build splices this in at the demo's marker
;; (wat/splice.mjs) before `wasm-tools parse`.

;; A label, as UTF-8 bytes on the GC heap. Each byte is held as an i32
;; (zero-extended): array.get returns an i32 for i32.store8, and the element
;; is mutable so array.set can fill it.
(type $bytes (array (mut i32)))

;; A picker's option labels, as retained GC byte arrays (one per option).
(type $opt-list (array (mut (ref null $bytes))))

;; One node of the export, as the contract's flat record plus its label:
;; the scalars mirror the ABI record's fields, the label is a GC byte
;; array (null = none). The contract's tree is a flat, pre-ordered list,
;; so the list is the tree.
(type $flat (struct
  (field $kind i32)          ;; 0 text, 1 button, 2 container, 3 input, 4 image, 5 link, 6 picker, 7 dialog
  (field $id i32)            ;; 0 = none
  (field $parent i32)        ;; 0 = none
  (field $color i32)         ;; the WIT color token
  (field $size i32)          ;; the WIT size token
  (field $direction i32)     ;; containers and dialogs: 0 row, 1 column, 2 grid
  (field $align i32)         ;; containers and dialogs: 0 start, 1 center, 2 end
  (field $width i32)         ;; inputs: characters; images and containers: host units
  (field $height i32)        ;; images and containers: host units (0 = the host's default)
  (field $positioned i32)    ;; containers: 1 = the x/y are relative to the parent
  (field $x i32)             ;; containers: the host's units
  (field $y i32)             ;; containers: the host's units
  (field $z i32)             ;; containers: the stacking order (0 = none)
  (field $gap i32)           ;; containers: the child gap (0 = no gap)
  (field $padding i32)       ;; containers: the host's units
  (field $stretch i32)       ;; containers: 0 none, 1 main, 2 cross, 3 both
  (field $overflow i32)      ;; containers: 0 clip, 1 scroll
  (field $background i32)    ;; containers: 0 none, 1 panel, 2 bar, 3 accent
  (field $border i32)        ;; containers: 0 none, 1 line, 2 ring
  (field $radius i32)        ;; containers: 0 none, 1 small, 2 large
  (field $shadow i32)        ;; containers: 0 none, 1 raised
  (field $cursor i32)        ;; containers: 0 default, 1 pointer, 2 grab, 3 grabbing, 4 resize
  (field $columns i32)       ;; containers: grid columns per row (0 = the host's default)
  (field $label (ref null $bytes))
  (field $href (ref null $bytes))  ;; links: the URL the host opens (null = none)
  (field $index i32)         ;; position among the parent's children
  (field $options (ref null $opt-list))  ;; pickers: the option labels (null = none)
  (field $selected i32)      ;; pickers: the 0-based index of the chosen option
  (field $subtle i32)        ;; buttons: 1 = a subtle, link-like appearance
))

(type $flats (array (mut (ref null $flat))))
