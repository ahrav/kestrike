`regression_gap` of `scripts/verify-receipts.py` credits a `#[test]` fn
only where each group around it is the block of a `mod` item on the
test's path or stands in the input of a macro call that stands where an
item stands, which is where rustc 1.99.0 lists a test. `local_item` holds
a fn inside any other group of its scope, so the walk keeps no list of
blocks outside a macro's input. A macro call stands where an item stands
at the opening of its scope, behind the `;` or the `}` that ends the item
before and behind an attribute of its own, as `item_place` reads the mark
ahead of the path to the macro. A call that stands anywhere else, behind
the `=` of a `const` or a `static`, behind an operator there, inside
parentheses or square brackets that are no macro's, or as a type, gives
an expression or a type, which holds an item only inside a block: a fn
in its input is local whatever the macro gives back, and the walk holds
it so without expanding the macro. A macro under the raw identifier of a
keyword, as `r#type!`, is a macro call: `macro_call` reads the `r#` ahead
of the word.
Of the forms that
`docs/decisions/2026-12-07-1527-the-walk-reads-an-attribute-by-its-tokens-weighs-the-cfg-of-an-include-call-and-takes-a-test-inside-a-fn-body-for-none.md`
names as credited still, these are closed, and that file stays as it
landed: the block of `const HELD: () = unsafe {`, a block in parentheses
that a `const` is set to, a closure's block in the call that a `static` is
set to, the block of an enum's discriminant, of an array length in a
struct and of a const argument of a header, and the body of a fn behind a
braced type macro in its return type. Closed with them are a test in the
block of an `impl` or of a `trait`, in a block that a `!` negates, and in
the block of a `mod` item whose header the walk reads as no item, which
that entry has the walk read as a test of the scope around. In the input
of a macro call that stands where an item stands, from the mark that
opens its group, the walk reads as that entry states, with one block
more: local are the body of a fn, a const argument of its header and the
block next to the `=` of a `const` or a `static`, and any other group is
the macro's grouping. So three forms stay open. Two stand inside the
input of such a call alone. The walk credits still a test in another
group that is no module where the macro passes the group through, as in
the input of a second macro call that a `const` there is set to, and it
refuses still a test behind the tokens of a whole fn item or behind
`const HELD: u8 = {` where the macro gives the items of those braces.
The third is a `mod` item in the parentheses or the square brackets of a
macro call that stands where no item stands, in the layout in which the
walk reads an item: `mod in_round {` on a line of its own behind
`const SET: u8 = block!(`, with `#[test]` on the line above `fn t() {}`
inside, and the same in `block![` with a module `in_square`.
`direct_matches` asks `local_item` of a fn alone and keeps a `mod` item
inside parentheses or square brackets direct, so the walk follows the
item and credits `in_round::t`. rustc 1.99.0, building the crate with
`--test`, lists neither `in_round::t` nor `in_square::t`, and it lists
the test of the same module in `wrap!(`, a call that stands where an
item stands. Written on one line the same tokens hold no item that
either reader reads, since a signature counts where it opens its line,
and both refuse the test. The case
`test_a_catalog_test_behind_a_mod_item_inside_a_block_that_is_no_module_is_refused`
holds what each reader answers for the three modules. An
item whose header the walk reads as none, with a mark of direction
between its words or behind an attribute on its own line, as
`#[test] fn t() {}` on one line, is refused as before, and the rest of
that entry's list stands. The
catalog's resolver reads through the walk's readers: `direct_tests` asks
`marked_test` and `local_item`, and `module_declarations` asks
`local_item` of a `mod` item, so that it follows none inside the body of
a fn or the block of a `const`, and reads a `path` value with
`attributes_above` and `bracket_paths`, which `path_values` calls too;
the pattern `PATH_ATTRIBUTE` is gone. So the sentences of that
entry on what the resolver reads by line patterns of its own, and on a fn
inside a body that it holds, are closed: the two readers hold the same
tests under each layout it lists, and the resolver holds the tests under
`#[test]` above an attribute that wraps over lines or above a comment's
line, which it held not. Four differences stay. Behind a `path` value
inside `cfg_attr` the walk follows the value's file and the default place,
and the resolver reads the module as one it does not follow. A `mod`
item behind an attribute on its own line is an item to the resolver,
whose pattern takes the attributes ahead of the word `mod`, and none to
the walk, whose pattern of an item's header six readers share and this
change leaves as it is. And a `mod` item that a macro call passes
through its braces is followed by the resolver, as rustc lists its
tests, and not by the walk, which follows no `mod` item inside a block
of braces. And a `mod` item in the parentheses or the square brackets of
a macro call that stands where no item stands, the third open form, is
followed by the walk and not by the resolver, whose
`module_declarations` asks `local_item` of it: there the resolver
answers as rustc lists and the walk does not.
Reason: each closed form credited a test that no build lists on a source
that rustc compiles, and a list of local blocks grew with each reading of
it, by three forms and then by five. rustc lists a test by one rule, that
each block around it is a module's, and outside a macro's input the walk
can hold that rule itself. Inside a macro's input it cannot: one crate
with the tokens `read! { const HELD: u8 = { #[test] fn t() {} 0 }; }`
lists `t` or not by the macro's definition alone, and the walk expands no
macro, so a brace there keeps the reading that credits a test wrapped by
`proptest!`. No test of the tree stands in a block that is no module, and
over every tracked Rust file the walk gives each test ID it can name the
answer it gave before. The resolver asks the walk's readers in place of
patterns of its own because two readers of one attribute had drifted
apart on each layout that entry lists and on two that rustfmt writes. A
call's place is read and its macro is not expanded because the place
alone decides it: rustc 1.99.0 lists no test of ten such calls, behind
an `=` in each of the three marks of a call, behind an operator and a
path, in parentheses, as an array's length and as a type. A call in
parentheses or in square brackets holds a fn with no brace around it,
so `local_item` weighs each mark of a group where it weighed braces, and
`marks_ahead` keeps the counts of a file so that its tests are counted
about once together.
