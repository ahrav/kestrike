`regression_gap` of `scripts/verify-receipts.py` weighs the ways of each
root of a test's target, the library's and the binary's, where it weighed
those of the first root that has one: cargo builds each root with its
harness, so a test that the library's item rules out and the binary's item
brings in has an ID. A predicate that does not parse on a way to a
declaration of the test in the regression file refuses the ID also where a
build meets another declaration of the name, ahead of it or behind it,
and it does so also on a declaration of the test and on a `mod` item of a
name on the way that stands under `#[cfg(any())]` or `#[cfg(false)]`,
which gives no way to the test: the walk refuses an ID where a predicate
on its way fails the walk's own reader, wherever the attribute stands.
rustc 1.99.0 refuses the file for a fault of its lexer anywhere, as a
delimiter that does not match, and for a malformed predicate that it
evaluates; it evaluates an item's `cfg` attributes in source order and
reads none behind the first false one, so behind a false `cfg` the refusal
of a predicate with matched delimiters, as `not(a, b)`, is the walk's own
rule, stricter than the compiler and toward refusal. The walk reads no
other attribute of a file for a parse failure, since a macro's body may
hold the words of a `cfg` that are no predicate yet. A way that
the walk cannot weigh for a bound of its own, and one whose conditions no
build meets, refuse the ID only where no build meets another. `cfg_formula`
refuses a keyword and a reserved word of edition 2024 as the name of an
option, and the raw identifier of `crate`, `self`, `super`, `Self` and `_`,
as rustc 1.99.0 does, and it refuses by its text a predicate that nests
deeper than 64 parentheses, where its recursion ended `admit` with a
traceback near a thousand. `crate_source`, the reader of the shared walk,
gives a file's text as rustc gives it to its lexer, without a byte-order
mark at its first character and with a line feed for each carriage return
that a line feed follows, and `cfg_value` refuses a carriage return that
stands alone in a value. No tracked Rust file holds the mark or a carriage
return, and no predicate of the tree holds a keyword or nests past a few
levels, so no verdict of the tree moves. This entry extends
`docs/decisions/2026-12-06-0805-a-regression-test-counts-where-some-test-build-meets-every-condition-on-a-way-to-it.md`,
whose sentence that a predicate that does not parse refuses the ID now
holds beside a met declaration, and whose bound of 16 names now stands
beside a bound of 64 parentheses. Reason: each of the six is a place where
the walk read otherwise than rustc and cargo do, five of them toward credit
for a test that no build compiles and one toward the refusal of a test
that cargo runs. The bound stands in place of a second parser because the
evaluation recurses as the parse does and no source nests that deep. The
reader normalizes the text in one place because the mark and the pair
change what an attribute line, an inner attribute and a shebang are for
each reader behind it. A source on a later root's way that cannot be read
now refuses the ID also where an earlier way is met, which is the cost of
reading each way for a predicate that does not parse.
