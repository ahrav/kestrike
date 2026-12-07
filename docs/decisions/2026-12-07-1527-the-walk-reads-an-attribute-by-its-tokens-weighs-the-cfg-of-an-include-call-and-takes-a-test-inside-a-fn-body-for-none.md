`regression_gap` of `scripts/verify-receipts.py` reads five more shapes as
rustc 1.99.0 does. An attribute of an item or of an `include!` call is read
by its tokens, wherever its lines break: with blank or a line's end behind
its `#`, on the line of the item before, behind a form feed, and above an
attribute whose brackets nest to any depth, a `cfg` is a condition of the
item, `cfg(any())` and `cfg(false)` take it out of every build, a `path`
value names the file of a `mod` item, and `test` makes a fn a test, in
`regression_gap` and in the lists of `scripts/subject-lists.py` alike,
which read an item through the same `direct_matches` and `path_values`; no
row of a list moves, and the header of that script states the rule. An
inner attribute at a scope's head is read behind another whose brackets
nest to any depth. A `cfg` on an `include!` call, or ahead of a group
around one, is a condition of each `mod` item of the included file and of
the files it includes in turn, weighed with the rest of the way; a call
under `cfg(any())` or `cfg(false)` is followed in no build, as before. A
`#[test]` fn inside the body of a fn, or inside the block that a `const` or
a `static` item is set to, is local to that block and no test of the
scope; a test inside the block of a macro call or a `macro_rules!` arm
stays one. A brace between the angle brackets of an item's header, as in
`-> Wrap<{ 1 }>`, is a const argument and no body, and the brace of a fn
is a body only behind the parameter list of its header, so the word `fn`
and a name with a brace next, which only a macro takes, open none. The
attribute `test` counts under its raw identifier `r#test`
and with blank beside the word. Blank between two tokens of an attribute,
and of the header of a fn, a `const` or a `static` whose body is looked
for, is what rustc's lexer reads as blank, the marks of direction U+200E
and U+200F with it. A predicate of an `include!` call that fails its
reader refuses an ID beside a `mod` item of the call's file under
`cfg(any())` or `cfg(false)` as beside one that a build meets. The
catalog's resolver reads the same run: `under_unbuilt`, which
`module_declarations`, `direct_items` and `crate_roots` ask of a `mod`
item, a fn and an `include!` call of a crate root, reads the attributes by
their tokens through `attributes_above`, in place of the pattern `UNBUILT`
and the reader `unbuilt_gates`, which are gone; the entry
`docs/decisions/2026-12-07-1500-the-catalog-s-resolver-reads-a-cfg-that-no-build-meets-through-the-walk-s-pattern.md`
names them, and that file stays as it landed. So the resolver and the walk
hold the same tests under a `cfg` attribute that no build meets where its
lines break otherwise than rustfmt writes them. The resolver reads the
other two attributes by line patterns of its own, as before: a `path`
value through `PATH_ATTRIBUTE`, among the attribute lines that
`ATTRIBUTES` takes above a `mod` item in `module_declarations`, and the
attribute `test` as the line `#[test]` alone, among the attribute lines
that `FN_PREFIX` takes above a fn in `direct_tests`. So beside
`# [path = "other.rs"]`, or a `path` value on the line of the item before,
the resolver follows the module's default place where rustc and the walk
follow the named file: it holds a test of the default place, which the
walk holds not, and none of the named file, which the walk holds. And
under `# [test]`, `#[r#test]`, `#[ test ]`, `#[test] #[ignore]` on one
line and `#[test]` on the line of the item before, the walk holds the
test, which rustc lists, and the resolver holds none. A fn inside the
body of a fn, or inside the block that a `const` or a `static` is set to,
is a fn of the scope to the resolver's `direct_items`, which leaves out
the fns of inline `mod` blocks alone: the resolver holds a test there
that the walk refuses and rustc lists not. Issue 3124 holds these
readings of the resolver. This entry
amends
`docs/decisions/2026-12-07-0300-the-walk-reads-a-raw-cfg-a-cfg-that-a-cfg-attr-yields-and-a-cfg-ahead-of-a-block-around-a-test.md`
in its sentence on what the walk credits still, and that file stays as it
landed: a `cfg` other than `cfg(any())` and `cfg(false)` on an `include!`
call or ahead of a block around one, an attribute on a line that the walk
took for no attribute line, and a `#[test]` fn inside a fn body leave that
list. The rest of that list stands, and the walk credits still a test
under a condition that a macro reads by its own grammar, as the `else`
branch of a `cfg_if!`, a test in a file that rustc refuses for a fault
elsewhere in it, and a test in each block that is no module and that the
walk takes for no body. The rule is this: the walk takes as local the
body of a fn, which is the first brace behind its parameter list outside
parentheses and square brackets, with a const argument passed over, and
the block next to the `=` of a `const` or a `static`; a test in any other
block that is no module is credited, also where rustc lists none.
Examples are the block of `const HELD: () = unsafe {`, a block in
parentheses that a `const` is set to, a closure's block in the call that
a `static` is set to, as `LazyLock::new(|| {`, the block of an enum's
discriminant, of an array length in a struct and of a const argument of a
header, as behind `fn outer() -> A<{`, and the body of a fn behind a
braced type macro in its return type, whose braces the walk takes for the
body; issue 3124 holds them. It refuses still a test under a `cfg`
attribute that a macro call takes among its tokens and drops, a test
behind a `cfg_attr` whose `cfg` holds no one predicate, also in a build
that never evaluates it, and a test in the braces of a macro call's input
that reads as the body of an item, behind the tokens of a whole fn item,
parameter list included, behind `r#fn` with such tokens, whose word the
walk reads as `fn`, or behind `const HELD: u8 = {`, where the macro gives
the items of those braces and rustc lists the test.
A mark of direction between the words of the header of a `#[test]` fn or
a `mod` item, as in `mod<U+200E>m {`, is read as before, by the pattern
that six readers share: the walk reads no item there, so it refuses such
a test and reads a test inside such a block as one of the scope around.
Reason: in each of the first four the walk credited a test that no
build lists, on a source that rustc compiles, and under `r#test` it refused
one that every test build lists; none stands in the tree, and over every
tracked Rust file the walk gives each test ID it can name the answer it gave
before, so no verdict moves. The attributes are read by one run from the
item's signature back and not by a wider pattern of an attribute line,
because six readers share that pattern and the run changes none of them.
The conditions of an `include!` call ride in the state of the walk in the
included file, so `cfg_met` weighs them with the one parser and no second
reader of a call enters. A fn body is found from the item's header and a
macro call's block is left alone, because a macro that wraps a test, as
`proptest!` does, gives cargo a test of that name, and the walk expands no
macro. The `else` branch of a `cfg_if!` stays credited for the same reason:
what `else` means there is the macro's grammar, and a macro that keeps both
branches would lose its test to a rule that negates the first.
