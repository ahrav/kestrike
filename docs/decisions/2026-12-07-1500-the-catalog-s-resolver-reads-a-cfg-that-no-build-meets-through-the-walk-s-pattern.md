`module_declarations` of `scripts/verify-receipts.py`, the resolver under
`declares_test` and `control_text`, reads a `mod` item's `cfg` that no
build meets through `UNBUILT`, the pattern of the shared walk, and its own
pattern `NEVER_COMPILED` is gone. So `admit` follows no `mod` item under
`cfg(r#any())`, under `cfg(false)`, under the raw attribute name `r#cfg`
or under such a predicate with the comma that may end its list, as it
followed none under `cfg(any())`: a catalog test that the inventory
derives and that stands only behind such an item is a `nonexistent-test`,
and a control whose module has a second item beside such an item takes its
text from the item that a build compiles. `module_texts` reads the head of
each scope through `unbuilt_scope` of the walk: a file or an inline block
that opens with `#![cfg(any())]` or `#![cfg(false)]`, in the same
spellings, alone or among its other inner attributes, is the scope of no
module, so a catalog test in it or in a module below it is a
`nonexistent-test` too. The resolver reads each file without a byte-order
mark at its first character, as rustc and the walk read it, so such an
attribute behind the mark opens its file and a test behind the mark is
one. `direct_items` takes no fn under such a `cfg`, which stands above the
fn with blank and its other attributes alone between them, and
`crate_roots` splices no `include!` call of a crate root under one, each
through `under_unbuilt`, which the walk's `included` reads too: a catalog
test on such a fn or in a module that only such a file declares is a
`nonexistent-test`, and a control takes its text from the fn that a build
compiles beside such a fn of its name. The same holds inside a group, a
macro call's braces, parentheses or square brackets, that stands under
such a `cfg`: the resolver takes no fn, no `mod` item and no `include!`
call of a crate root in it, through `unbuilt_group`, which reads the
groups as the walk's `block_conditions` gives them. `cfg(not(r#any()))`
stays followed on an item and at a scope's head, and so does
`cfg(r#false)`, which names an option. The resolver weighs no other
predicate: it follows an item under `cfg(all(any(), unix))` and under a
`cfg` that a `cfg_attr` yields as it did, and the workspace lane's listing
judges such a test.
Reason: rustc 1.99.0 lists no test under any of the four spellings, on an
item or at a scope's head. The resolver read `cfg(any())` alone on a `mod`
item, through a pattern of its own, and none on a fn, above an `include!`
call or ahead of a group around one of them, and no inner attribute, so
`admit` accepted a catalog test that no build holds, and it refused the
control of a module for the file that an item under such a spelling names
beside the built one, and the control of a fn for the fn under such a
`cfg` beside the built one. The raw identifier added to that second
pattern would have left two places that state the predicate, and the
change that taught the walk's pattern the raw identifier had left the
second one as it was. No tracked Rust file holds a `mod` item under one of
the four spellings, a fn or a crate root's `include!` call under such a
`cfg` in any spelling, a group under one around a fn, a `mod` item or such
a call, or opens with such an inner attribute or with a byte-order mark,
so no verdict of the tree moves.
