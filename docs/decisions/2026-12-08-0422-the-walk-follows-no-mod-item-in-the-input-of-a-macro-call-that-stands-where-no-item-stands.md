`direct_matches` of `scripts/verify-receipts.py` asks `local_item` of a
`mod` item as it asks it of a fn, so the walk of `regression_gap`
follows no `mod` item inside a group that makes an item local: in the
parentheses or the square brackets of a macro call that stands where no
item stands, behind the `=` of a `const` or a `static`, behind an
operator there, or as a type. This closes the third open form and the
fourth difference between the readers that
`docs/decisions/2026-12-07-2250-the-walk-credits-a-test-only-where-each-brace-around-it-is-a-module-s-or-a-macro-s-input.md`
names, and that file stays as it landed: for `mod in_round {` on a line
of its own behind `const SET: u8 = block!(`, and the same in `block![`,
the walk now refuses `in_round::t` as the catalog's resolver does and as
rustc 1.99.0 lists none. Refused with it are a test of a module in a
call that is a type, in a call behind an operator, in such a call inside
an inline module, of a `mod` item that names its file there by a `path`
value, and of a module in the parentheses of a call that stands where an
item stands inside the input of one that does not. A `mod` item in the
parentheses or the square brackets of a call that stands where an item
stands stays an item of its scope, as rustc lists its tests. A `mod`
item under `#[cfg(any())]` inside such a local group gives no condition
to the scope's own module of its name, so a predicate on it that does
not parse refuses no test of that module. `module_names` and
`module_steps` read through `direct_matches`, so the lists of
`scripts/subject-lists.py` take no file from such an item either, and
its header says so. Two forms of that entry stay open, both inside the
input of a call that stands where an item stands: there the walk and the
resolver take any group that is no body for the macro's grouping, so
both follow a `mod` item in the parentheses of a second call that a
`const` there is set to, where rustc lists no test, and the walk refuses
still a test behind the tokens of a whole fn item or behind `const HELD:
u8 = {` where the macro gives the items of those braces. Three
differences between the readers stay, as that entry states them: a
`path` value inside `cfg_attr`, a `mod` item behind an attribute on its
own line, and a `mod` item that a macro call passes through its braces.
One form more is open, and a difference with it, which that entry does
not name and this change leaves as it found it: `included` takes an
`include!` call at a line's start for one that gives its file's items to
the scope wherever the call stands. Behind `const INCLUDED: u8 =`, where
the call gives an expression, the walk follows a `mod` item in the
parentheses of a macro call that opens the included file, since that
call stands at the file's opening, where an item stands, and credits the
module's test; rustc 1.99.0 lists none, and the resolver, which reads
the file's text in the place of the call, refuses it. The case of the
self-test that runs the forms above through both readers holds what each
answers for this one. One reading changes on a file that rustc refuses:
a mark that opens a group and that none closes, as the parenthesis of
`#[cfg(all(test)]`, holds each item behind it in its file, and the walk
now takes a `mod` item there for local, as it took a fn there before and
as the resolver takes both. The item under that attribute itself stands
ahead of the mark and refuses its test by the predicate as before. A
`mod` item behind the mark gives the walk no way and no condition, as
one in any local group gives none, so each answer that stood on a way
through such an item moves. A test that only such an item leads to is
refused where it was credited. A test that an item of the name ahead of
the mark leads to is credited where the item behind the mark refused it:
by a predicate of its own that does not parse, as `not(a, b)`, on an
item that a build compiles or on one under `#[cfg(any())]` or
`#[cfg(false)]`, by such a predicate on a test in its block, or by a
file it names that cannot be read. rustc lists no test of such a file
either way. The case of the walk's own rule holds those four credits as
a bound of the rule.
Three cases of the self-test held `mod` items behind such an attribute.
Two now hold each such item as the last of its file, with every
assertion as it was, and each asserts the new reading of an item behind
the mark. The third holds a refused declaration beside one that a build
meets, and with the item behind the mark local it kept passing on one
declaration of its `mod` item. It now holds the item under the attribute
as the last of its file too, and beside it a second pair under
`#[cfg(not(a, b))]`, which closes each mark it opens and so holds no
item behind it, with the refused declaration first, on a `mod` item and
on a test, and it asserts how many declarations of each name the walk
holds.
Reason: rustc lists a test only where each group around it is a
module's, and a macro call outside an item's place gives an expression
or a type, which holds an item only inside a block. `local_item` holds
that rule for a fn and for the resolver's `mod` item already; the walk
alone kept a `mod` item in parentheses or square brackets direct, and so
credited a regression test that no build runs. One rule for both kinds
and both readers leaves no second list to drift. Over every tracked Rust
file the walk gives each test ID, each module path and each scope the
answer it gave before, and no row of the subject lists moves, since no
`mod` item of the tree stands in such a group. The reading of a file
with a mark that never closes moves both ways, on a file of which cargo
lists no test: the walk takes no way through a `mod` item behind the
mark, so a credit that stood on such a way becomes a refusal, and a
refusal that stood on such a way alone is lifted.
