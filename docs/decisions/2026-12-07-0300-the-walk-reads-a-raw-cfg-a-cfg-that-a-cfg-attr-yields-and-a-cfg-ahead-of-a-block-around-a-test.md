`regression_gap` of `scripts/verify-receipts.py` reads four more shapes of a
`cfg` condition as rustc 1.99.0 does. The raw identifier `r#cfg` names the
attribute as the word does, on an item, at a scope's head and on an
`include!` call. A raw string that more than 255 `#` delimit is no value of
a predicate, so the predicate does not parse and the ID is refused, as rustc
refuses the file for a fault of its lexer. A test inside a block that is no
module, as a macro call's, stands under the `cfg` attributes ahead of each
group of braces, parentheses or square brackets around it, beside its own.
So does a `mod` item on the way inside a group of parentheses or square
brackets, which the walk follows, and an `include!` call inside a group
under `cfg(any())` or `cfg(false)` is read in no build, as one with such an
attribute above it, in `regression_gap` and in the lists of
`scripts/subject-lists.py` alike, which read the call through the same
`included`; no row of a list moves, and the header of that script states the
rule. A comma that ends the list of such a `cfg`, as in `cfg(any(),)`,
leaves it the predicate that no build meets, on an item, at a scope's head,
on an `include!` call and ahead of a group. A `cfg` that a `cfg_attr`
yields, itself or through a `cfg_attr` of its list, is the condition that
the predicate `P` of the `cfg_attr` fails or the predicate `Q` of the `cfg`
holds; the walk writes it `not(all(P, not(Q)))` and weighs it with the
others, and a `Q` that is no one predicate refuses the ID by the walk's own
reader, also where rustc reads it in no build that compiles. A `cfg_attr`
with no comma behind its predicate, and one whose predicate fails the reader
ahead of a list that yields no `cfg`, refuses the ID the same way: rustc
reads a predicate, a comma and then the list, and it evaluates the predicate
whatever the list holds. The walk follows a `cfg_attr` of a list through 32
of them and reads the next as the empty text, a bound of its own where rustc
reads thousands and the walk's recursion would end the program. The walk
keeps its refusal of a predicate that fails its reader behind a false `cfg`,
which is stricter than the compiler. This entry amends
`docs/decisions/2026-12-06-0805-a-regression-test-counts-where-some-test-build-meets-every-condition-on-a-way-to-it.md`
in its sentence on what the walk credits still: the words of a `cfg` inside
a `cfg_attr` are weighed now, on an item, at a scope's head and ahead of a
block. It credits still a feature that no manifest declares, an option that
only another target's build sets, a `cfg` other than `cfg(any())` and
`cfg(false)` on an `include!` call or ahead of a block around one, a macro
that drops a test (and it refuses a test under a `cfg` attribute that a
macro call takes among its tokens and drops, since it expands no macro), an
attribute on a line that the walk takes for no attribute line, as one with a
blank between its `#` and its bracket, a `#[test]` fn inside a fn body,
which rustc lists in no build, and an attribute of a `cfg_attr` list that
rustc refuses and that is no `cfg` and no `cfg_attr`, as an empty one
between two commas. Reason: each of the four is a place where the walk
credited a test that no build lists, on a source that rustc compiles or
refuses, and none stands in the tree, so no verdict moves. A `cfg_attr` is
weighed and not refused because the condition it yields is one predicate
over the same options, which the one parser reads; the composed text takes
`P` and `Q` as one predicate each, so no second parser enters. The refusal
behind a false `cfg` stays because it can refuse an ID that a build lists
and can credit none that no build lists; a test that some build compiles and
the walk refuses for it is the case that narrows it to what rustc's lexer
refuses.
