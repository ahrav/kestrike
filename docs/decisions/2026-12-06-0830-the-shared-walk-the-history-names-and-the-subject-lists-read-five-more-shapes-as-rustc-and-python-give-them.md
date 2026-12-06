The shared walk of `scripts/verify-receipts.py` follows no `include!` call
that has `#[cfg(any())]` or `#[cfg(false)]` among the attributes above it:
rustc takes such a call out of every build, as it takes an item, so the
file adds no item to the scope that holds the call, in `regression_gap` and
in the lists of `scripts/subject-lists.py` alike. The walk followed the call
before and credited a test that came in through it alone. `crate_roots` of
the same script, which splices each sibling file that a crate's root
includes into the root's text, reads that file with `crate_source`, the
walk's own reader, and keeps the line of a call whose file that reader
cannot read: one that is absent, no regular file of the crate, no UTF-8,
over the byte bound or cut inside a block comment. The read of an absent
file ended `admit` with a traceback before, and a comment that never closes
took each item behind the call out of the root. A test that only such a
file could declare has no witness. `history_names`
reads the header of a history constructor, its parameter list and its
return type in the masked code alone, where it searched the header in the
view that keeps the words of a literal, and it reads a constructor's name
with its `r#`, keeps the constructor by its word and finds a call by that
word with or without the `r#`. `scripts/subject-lists.py` ends with 2 and
the line that names the file where the script it loads, or that script's
lexer, ends its own load with an exit. None of the five shapes stands in
the tree, so no verdict and no row of a list moves. This entry extends
`docs/decisions/2026-12-06-0552-the-shared-walk-and-the-subject-lists-read-six-more-shapes-as-rustc-does.md`,
whose sentence that the walk weighs `cfg(any())` and `cfg(false)` on the way
to a test now holds for a call as for an item, whose rule for an `include!`
of a file that cannot be read now holds in both readers of the call, and
whose status 2 for a load that fails now holds for a load that exits, and
`docs/decisions/2026-12-06-0640-a-history-constructor-s-parameter-list-runs-to-the-parenthesis-that-closes-it.md`,
whose constructor may now have a raw name. An `include!` of a file that
cannot be read is still passed over whatever stands above the call: the
walk cannot prove that a build compiles a call, since the condition can
stand on the block or on the `mod` item around it, and a crate that no
configuration compiles fails the `workspace` lane. Reason: the first
reading credited a regression test that no build compiles, the kind of
credit the walk exists to refuse, and the cure is the test that
`direct_matches` applies to an item. The second reader crashed on the input
the first passes over, so a tree that builds could not be judged at all,
and one rule for both readers is the smaller contract. A header found in
one view and closed in another paired the words of a string with the
parentheses of code, and a name that stops at `#` refused every row of a
constructor that rustc accepts. An exit of a loaded file gave the program a
status of that file's choosing, 1 among them, which is the status of a list
that differs.
