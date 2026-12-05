`scripts/subject-lists.py` reads a Rust file as code. One pass sets aside
each comment and each literal: a line comment, a block comment with the
comments nested in it, a string, a byte string, a C string, the raw form
of each and a character literal, with a lifetime's quote left as code. The
`use` declarations, the split of a `use` tree, the item of the block
`mod verification` and the block's end are read over what is left. A
qualified path counts in the code, past comments between its segments, and
as written in a comment or a literal. A file that a `mod` item names by a
`path` attribute, plain or inside `cfg_attr`, is the module of that item
and not the module of its name, found as rustc finds it, and a file that
such a file declares is a module below it; an item under `cfg(any())` or
`cfg(false)` names no file. Seven shapes that review found in this read
are read as rustc reads them, each with a case of the small tree that
failed first. A `path` value written as a raw string names its file. The
two conditions drop an item as an attribute of their own and not as words
inside a `cfg_attr`. A segment of a qualified path runs to the end of its
word, a letter outside ASCII included. A harness that shares its module
with another file names that file. A file that a path-named file declares
by name is followed from the module of that chain alone, with the files
that its own values name. A file that a value names and that an item
without a value declares by its name is both modules. An item whose
values all stand inside `cfg_attr` names its default file as well, as the
module of the item. This entry corrects one sentence of
`docs/decisions/2026-12-05-1650-a-harness-s-and-a-model-s-subjects-stand-in-lists-that-a-program-writes.md`:
the lists no longer equal the reader's rule on every row. Three rows of
`verification/loom/subjects.json` differ. `kept_model.rs` gains
`workers.rs`, which declares it. `net/client/route_model.rs`, which
`route.rs` declares, loses `client.rs` and `client/early_retire.rs`, the
parent and the sibling that its name gave it. `volume_memo_model.rs` loses
`failover/takeover.rs`, since its import `takeover::tests::with_c_and_b`
is of the test module in `takeover_tests.rs`. No row of the Kani list
moves. Reason: the program read Rust by patterns over the raw text, so
each review found one more shape in which a comment changed a row. A brace
in a comment inside a `use` group dropped the group's files, and a
semicolon in a comment between a block's name and its brace had the file
read whole, with imports from outside the block in its row. No tracked
Rust file holds either shape, so the pass moves no row and is for texts to
come: with it a comment or a literal adds a path to a row where it writes
one, as the rule states, and neither hides nor cuts a path of the code. A
file's name is its module only where no `path` attribute places it, and
the three rows above were counted from a parent that the file does not
have or stopped short of a module that an item places. The condition of a
`cfg` is not weighed but for the two forms that no build meets:
`crates/kestrike/src/lib.rs` declares its tree a second time under
`cfg(any())` for `cargo fmt`, and that item read as a declaration makes
every file of the crate a module below `tree`. Four reads stay as they
were. A file under a crate's `src/` is a module by its name whether or not
a `mod` item without a value declares it: the program looks for such an
item only to keep the name of a file that a value also names. The `holds` pattern of a map's entry says which file is a harness
over raw lines, as the map's reader does. A `path` value that a macro
builds names no file. A binary's root below `src/bin/` is read as a module
of the library, by its name. The count of `super` in a root file is the
one that the entry of 16:50 states, unchanged.
