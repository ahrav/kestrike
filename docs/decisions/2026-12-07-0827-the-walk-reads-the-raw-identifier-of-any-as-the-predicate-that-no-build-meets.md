`NEVER` of `scripts/verify-receipts.py` reads the raw identifier `r#any` as
the word: `cfg(r#any())`, with the comma that may end its list or without,
is the predicate that no build meets, on an item, at a scope's head, on an
`include!` call and ahead of a group around one, in `regression_gap` and in
the lists of `scripts/subject-lists.py` alike, which read an item through
the same pattern; no row of a list moves. `r#false` stays out of the
pattern: it names an option, which a build sets with `--cfg r#false`, so
the walk weighs it with the other options and credits a test under
`cfg(r#false)`. Inside a predicate that `cfg_formula` parses, `r#all`,
`r#any` and `r#not` ahead of a parenthesis are the combinators, as rustc
reads them, so the walk weighs `cfg(r#any())` on an item, on a test and
ahead of a group as it weighs `cfg(any())` there, and credits a test under
`cfg(not(r#any()))`; with no parenthesis behind it such a raw identifier
names an option. This entry adds to
`docs/decisions/2026-12-07-0300-the-walk-reads-a-raw-cfg-a-cfg-that-a-cfg-attr-yields-and-a-cfg-ahead-of-a-block-around-a-test.md`
behind its sentence on the comma that ends the list of such a `cfg`, and
that file stays as it landed: where it names `cfg(any())` and `cfg(false)`
as the two that the walk reads on an `include!` call or ahead of a block
around one, `cfg(r#any())` is the first of them in its other spelling.
Reason: rustc 1.99.0 reads `r#any()` in a `cfg` as `any()` and lists no
test under it, and it reads `r#false` as the name of an option. The walk
read the word `any` alone, so it followed an `include!` call under the raw
spelling, and one in a group behind it, and credited a test of a module
that came in through the call, which no build lists. On a `mod` item, on a
test and at a scope's head the spelling went to `cfg_formula` and refused
the ID, which credited nothing but refused a test that a build lists: the
one under `cfg(not(r#any()))`, which rustc 1.99.0 lists. The test of a
`mod` item beside a second item of its name under `cfg(r#any())` was
credited, as rustc lists it, and stays credited. There the change gives
what `cfg(any())` gives: a test under a predicate that a build meets is
credited, and one that no build lists gets the walk's other refusal, that
the file declares no such test or that no build meets its conditions. No
tracked Rust file holds `r#all`, `r#any` or `r#not`, so no
verdict of the tree moves. The sentence stands in a file of its own because
a landed entry file stays as it landed.
