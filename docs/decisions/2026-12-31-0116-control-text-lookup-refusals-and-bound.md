# 2026-12-31. A lookup of the control text holds its files to the checkout, counts a module on the way once, asks for the build script of a generated list, and one reader's retained source is bound at 1 GiB

The lookups of `crates/kestrike-tools/src/control_text/`, through which
`verify-receipts admit` takes the test of a workspace record, narrow at
three places and gain one bound. This is a change to what the tool
checks, under the entry of 2026-11-27 on what a port keeps. The
committed catalog holds none of the forms, so the admission credits the
records it credited.

1. A root and a module file that resolve outside the checkout are
   refused with the path, the file of a `#[path]` attribute and a link
   at a module's default place among them. The lookup asks the one
   containment check that holds a sibling file to its package,
   `included` of `roots.rs`, with the checkout's top (`in_checkout`).
   The top reaches the walk on the root it starts from
   (`Root::within`), and `libtest_root` of
   `crates/kestrike-tools/src/verify_receipts/witnesses.rs` asks the
   check for a lane's root. The walk closes its own descriptor of a
   module file ahead of the check, so the read stays within the four
   descriptors that the read of one source takes. The root is read by
   its path first, so a fault of the root's own read or of a sibling it
   includes comes ahead of this refusal.
2. A walk refuses, with the file that holds the declarations, a module
   on the way to the test that the lookup's build declares twice
   (`compiled_once` of `walk.rs`). A declaration that the gate passes
   and whose file is absent counts as one of the build's for a lookup;
   the listing walk keeps its fault of the absent file. Two
   declarations of the last module stay two scopes, which each reader
   of the scopes refuses.
3. A read refuses an including file of a tools package that holds no
   regular file `build.rs` at its top (`Generated::supplied` of
   `generated.rs`). It asks for that file at the default place and
   reads neither the manifest's `build` key nor a line of the script.

One `Reader` retains at most 1 GiB, 1,073,741,824 bytes, of source over
all its walks and builds: the texts and the masks of the scopes it keeps
and of the scope texts whose declarations it has read, and the runs of
attributes, the inline bodies and the paths that the index of a name's
declarations copies (`RETAINED` of `reader.rs`, `Declared::charge` of
`walk.rs`). The lookup that would pass the bound is a `FileTooLarge`
fault with the file of the scope that passes it. The reader keeps none
of that lookup's scopes, and what the walk read on the way stays read
and charged. The value is 128 times the 8 MiB of one root's splice.

## Reason

Each form is one that a lookup took for a test of the cited target
where the build compiles another text or none, and the count of a
walk's scopes alone bound what a reader kept.

## The measured peak

The reader of one admission over the committed catalog ends under the
bound. Its count only rises, so the end is the peak. The bound stops a
read that runs away and is no budget of the tree, whose cited sources
grow with each landing: the next power of two below would leave that
growth too little room and turn every admission red in time, and a
bound of 64 MiB refuses the committed catalog as it stands. The
figures, with the command, the trees and the host's kind, stand in the
record `control-text-reader-measures.md` of the campaign that wrote
this decision, outside this repository.

## Limits

1. A module header that does not open its line is no declaration to the
   walk, so a second declaration written so is not counted.
2. The bare call of `src/tools/mod.rs` is taken for the standard
   library's macros on the word of the seal cases under
   `crates/kestrike-tools/tests/measure/`. The reader asks nothing of a
   macro named `include`, `concat` or `env` that the file's own text
   spells.
3. A sibling file is held to its root's package, and the package is not
   held to the checkout, so the refusal of a file outside the checkout
   is of roots and module files. `bounded_text` of
   `crates/kestrike-tools/src/verify_receipts/source.rs` is a second
   containment check, which this decision leaves.
4. The presence of `build.rs` is no proof that the script writes the
   list.
5. The listing reader's holder of declarations, one for each lane root,
   counts its source and is not bound.

## Standing sentences

This decision adds to the two entries of 2026-12-30 under "Judges and
receipts" of [Decisions](../DECISIONS.md), the one that opens "The
catalog's admission takes a control's expected panic text from the
function that the compiler builds" and the one that opens "The tools
crate reads a test's source from the one root of its target alone": the
lookup they describe refuses the three forms above.

It adds one sentence to the entry of 2026-12-20 that opens "The lookup
from one root that `verify-receipts admit` places and reads a control's
test with owns a function's whole run of attributes": the lookup places
no function inside a macro call's input, so a record that cites such a
function reads as `nonexistent-test` before any text of it is read.

It replaces no sentence. The refusal of a module on the way that opens
with an inner `path` attribute, which the entry of 2026-12-26 under
"Tooling" states for the listing reader, holds for every lookup and
needed no change.
