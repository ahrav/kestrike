Check the ordering catalog in verification/orderings/expected.json against the scoped production files, and run each
row's weakening against its model tests in a copy of the checkout.

Usage:
  weaken-orderings check [--record FILE]
  weaken-orderings run --work DIR [--row ID]...

The catalog names the scoped `files`, the production files the GenMC kernel
package compiles by `#[path]`, and holds one row per site and step. A site
is one `Ordering` stronger than `Relaxed`, or one fence call, in a file's
production text: its text with each test-only element blanked, as
the tools library's `production_text::blanked` returns it. An element ends at
the close of its first `{...}` block at the latest, and the text of an
element that continues past that block is read as production text. A
scoped file holds no element that `analyzed` there lists as cut: each
test-only element ends at the same offset under every reading that applies
where it stands, at no `,` that may lie among its own generic arguments or
closure parameters, and, unless it is an item or a statement, outside
every macro's tokens. Orderings are read from the file's tokens as the
compiler's lexer yields them, outside comments, literals and test-only
elements: an ordering is `Ordering`, `::` and a variant, each name compared
with its `r#` dropped, and its call is the parenthesis group that directly
holds it, its method the identifier behind a `.` before the group. Fence
calls are read from the same tokens. A fence name is an identifier whose
name, its `r#` dropped, holds `fence`; a lifetime or a label is none. A
fence name behind `fn`, or behind `fn $`, is a declaration or a
definition and no site, one behind `$` and before `:` a matcher's
fragment, and a hook of `HOOKS` called as `S::NAME` whose path the
matcher delimits (no `$` stands before its first segment) is no site
while the file defines that hook with at least one body and every such
body holds no token but doc comments; a hook's body is the brace group
directly behind `fn`, the name, a closed generic list where one follows
and the parameter group, or the first brace group behind a return type
or a `where` clause that follows them, outside angle signs and
other than a macro's input `name!{..}`, before a `;`, so `fn NAME();`,
`stringify!(fn NAME)` and `stringify!(fn NAME, {})` define none. An
`fn NAME` among the tokens of a macro invocation or of a matcher, the
group directly before an arm's `=>` in a `macro_rules!` definition, one
inside the body of a repetition `$(..)`, or
one whose parameter group or whose header's end the reader cannot find,
as in `fn NAME $params {..}`, `fn NAME<$($t)*>() {..}` and `fn NAME() $body fn other() {}`, ends
the exemption for that hook in the file, so
each `S::NAME` call of the file is a site. A group behind `!` and the
operator of a repetition counts as a macro's tokens where the operator
stands directly behind the repetition's body or behind a separator of
one entry (one sign, a name, a lifetime or a literal; `::`, `->`, `=>` and `..` are
one entry each), whatever the
repetition's body ends in, so
`let _ = $($b &&)? !{ fn NAME() {} false };` ends the exemption too:
define the hook outside such an expression; behind a separator of two
or three signs (`$($b) && + !{ fn NAME() {} }`) the brace group is read
as a block and an `fn NAME() {}` in it as a definition of the hook. A
fence name before a parenthesis group is a call. Its path runs back over
`::`, names, raw ones included, a turbofish, generic arguments behind a
name, a `$` directly before the fence name, a leading `::` and a leading
qualified group `<..>`. A
strict or reserved keyword other than `crate`, `self`, `super` and
`Self`, or `_`, written without `r#` before a rooted `::` is no
segment, so the call starts at that `::`. A leading `<` opens a qualified
group where the angle rules below read a qualified path: where an operand
may start, which also holds behind a label that follows `break`, behind
an outer or inner attribute, behind a doc comment and behind a brace
group that ends a statement of a statement list (the file's top level or
a brace group other than a macro's input): a block, a `loop`'s block,
the body of an `if` with its `else` chain, of a `match`, a `while` or a
`for`, which is the first brace group of the header behind a name, a
literal, a group, `?`, `..`, `_` behind `as` or a turbofish's `>`, and
outside a `let` or `for` pattern, an `if`, `match`, `while`, `for` or
`loop` inside the header being one operand read to its last block, an
item's body, or a braced macro invocation, its path plain, rooted or
behind `$crate`, at a statement's start. Inside a macro's input,
`name!{..}` where the name is no plain keyword, and inside parentheses
and brackets, a block is an operand. A call whose path starts at `<` or
at a rooted `::`, in a flow statement whose header holds brace groups
and none of them reads as its body, is a callee the matcher cannot
delimit. So is a call, in any group, whose path starts at a `<` directly
behind a brace group, or at a rooted `::` behind an angle list whose `<`
stands directly behind a brace group. The `!` of a cast to a
never-returning function pointer ends no operand, so the brace group
behind it reads as no body (`if a == b as fn() -> ! {}`,
`match stop as fn() -> ! {..}`), and a call behind that statement's
braces whose path starts at `<` or at a rooted `::` is refused; with the
cast in parentheses the body is read.
In each of these places a leading `<` opens a qualified group
only where its `>` has `::` behind it. Any other
leading angle group is a comparison or a shift, and
the path starts at the rooted `::` behind it. The site spans from the
path's first token to the call's closing bracket and a `;` whose token
starts where that bracket ends. A `.` before the path makes a fence
called as a method; a `$` directly before the path or before its leading
keyword, and a name directly before the path, make a callee the matcher
cannot delimit. A macro fragment, a `$` directly ahead of a name other
than `crate`, of a parenthesis group (a repetition's body) or of a
brace group, may stand for any run of tokens, a part of a path among
them. So a fence call is a callee the matcher cannot delimit where a
fragment or a repetition stands anywhere ahead of the fence's name in
its statement, the `$` of a `$fence(..)` callee apart
(`$($a)* fence(..)`, `$op <Q>::fence(..)`, `let _ = $x + $fence(..)`).
The statement starts behind the nearest `;` directly in the call's
group, a repetition's separator apart, or at the group's start; a call
in the body of a repetition with no `;` ahead of it in that body is
refused, since its path may start ahead of the repetition
(`x $(::std::sync::atomic::fence($o))?`, `$(fence($o);)*`). In a group
that holds a fragment, and in a repetition's body, a call with a `>`
directly ahead of a `::` of its path is refused wherever the fragment
stands, since the fragment may hold that list's `<`
(`let _ = $n; <A>::fence(..)`). This refuses three kinds of code that the
compiler reads as written: a fence that opens a repetition's body
(`$(::std::sync::atomic::fence($o);)*`), which the tokens
alone do not tell from `x $(::std::sync::atomic::fence(..))?`, a
fence behind an operator with a fragment ahead of it in its statement
(`let _ = $n + fence(Ordering::SeqCst);`), and a fence behind a comma
with a fragment ahead of it, since a statement starts at a `;` and not
at a comma (`f($v, std::sync::atomic::fence(Ordering::SeqCst))`). The remedy is the fence on a
statement of its own behind a written `;` (`$($a)*; fence(..)`,
`$(n += 1; fence($o);)*`, `let n = $n; let _ = n + fence(..);`), a
path without an angle list, or the
function passed as `$fence:path`. An ordering passed directly to a fence call belongs to
the fence; an ordering nested deeper in the fence's arguments is a site
of its own. A scoped file's production text spells each ordering variant
as part of an `Ordering::` path and names each fence path only in a path
call whose callee the matcher delimits, a matcher's fragment, or a
forwarder invocation `name!(<type>, std::sync::atomic::fence);` whose
type holds names, `::`, `:`, `<` and `>`. Each `$fence` call, a fence
call whose path starts with a `$` directly before a fence name, sits in
the brace group of a `macro_rules!` definition that is one arm
`($name:ty, $fence:path) => {..}` and an optional `;`. That macro's
production invocations, at least one, all pass
`std::sync::atomic::fence`, lie in no other invocation's or
definition's group and follow the definition in its group with no token
between; no other macro receives the std fence. Macro names compare by
their ASCII form, `K` for U+212A. Where a forwarder's name and another
macro's name differ and neither has an ASCII form, the reading draws a
defect that names both and joins neither: the compiler joins such names
by NFC, and the check holds no normalizer. The check reads source
spelling and placement; it does not
resolve the macro. This binds each forwarder's source text to the std
fence; the type argument stays free.

A step is one level of weakening: `SeqCst` goes to `Acquire` for a `load`,
`Release` for a `store` and `AcqRel` for an `rmw`; `AcqRel` goes to
`Acquire` and to `Release`, so its site takes two rows; `Release` and
`Acquire` go to `Relaxed`; a `fence` row deletes the call and a `;`
directly after it. The matcher reads the `op` of an ordering from the
atomic method, called as `receiver.method(...)` or as
`receiver.method::<..>(...)` with no macro fragment in the list, whose
argument it is. A
compare-exchange's success ordering is an `rmw` and its failure ordering a
`load`, and `fetch_update`'s set and fetch orderings are an `rmw` and a
`load`, each read by argument position while no earlier entry of the
call's group is `<`, `>`, `->` or `=>`. A call's arguments are split at
each comma outside an angle list. An operand may start at the group's
first entry, behind a keyword other than `true`, `false` and `continue`,
which takes no operand (a name
behind `.` or `$` is no keyword), and behind any sign other than `::`,
`?`, `#`, `$`, a `>` that closed a list and a `!` that the read of an
`as` cast's type, described next, takes as the never type
(`f as fn() -> ! < n`). The `>` of a `for<..>` binder is the exception:
an operand may start behind it. A `<` behind `::`, or behind
a segment of a path in the type of an `as` cast, opens a list. The
cast's type is read forward from `as`: any of `*`, `&`, `const`, `mut`,
`dyn`, a lifetime and a closed `for<..>` binder; then `!`, or `fn`, which
`unsafe` and `extern` with or without an ABI string that has no suffix
may precede, or a path
that may start with `::` or with a closed `<..>` that has `::` behind it
and whose segments `::` joins, each with its list directly behind its
name or behind `::` (`as a::B<u8>::C<u8, u16>`,
`as &dyn for<'a> Tr<'a, u8>`). A `$` and a name are a segment where the
name is `crate` or has `::` behind it (`as ::$m::Word<u8, u16>`). Where
a parenthesis group stands behind `fn`, or in the place of a segment's
list, directly behind the segment's name or behind its `::`, and `->`
follows the group, the return type is read the same way
(`as fn(u8) -> Result<u8, u16>`, `as &dyn Fn(u8) -> Result<u8, u16>`,
`as &dyn Fn::(u8) -> Result<u8, u16>`). The read ends before the first
entry that is none of these and behind a segment's list that no `>`
closes. A `<` behind the place where the read ended falls under the
rules for every other `<`: one behind `::` opens a list, and one
directly behind a name, outside every open list, opens none, so a comma
behind it splits; inside a list that is open, a `<` behind a name opens
a nested one (`n as usize + width::<Result<u8, u16>, ()>() == m`). A macro
fragment that is no segment ends the read where it stands. A `$` and a
name with `::` behind it are a segment wherever they stand, so
`as &$lt ::core::result::Result<u8, u16>` is read as a path. A `<`
directly behind `$` and a name other than `crate`, outside every open
list, opens no list (`as $t<u8, u16>`, `as a::$t<u8, u16>`): the
fragment may stand for a whole type or for a parenthesis group, behind
which the compiler reads `<` as an operator. These spellings end the
read at the fragment: one in the place of a lifetime
(`as &$lt Word<u8, u16>`), of an ABI
(`as extern $abi fn(u8) -> Result<u8, u16>`), of a parameter group
(`as fn $p -> Result<u8, u16>`) or of the name before that group
(`as $f(u8) -> Result<u8, u16>`), and a
repetition `$(..)` (`as $($m::)* Word<u8, u16>`).
An `as` between the group of a repetition `$(..)` and the repetition's
operator `*` or `+` is the repetition's separator: the read of a
type starts at every other `as`.

A macro fragment is a `$` directly ahead of a name (a raw one, a
keyword and `_` included; `crate` apart), of a parenthesis group,
which is the body of a repetition, or of a brace group; every other
`$` is a plain token. A fragment may stand for a sign, a keyword, a
comma or a run of tokens, and the body of a repetition belongs to the
level the repetition stands in, nested ones too. The matcher credits
nothing a fragment could change.

A call has a method's name only from written tokens: `.name(..)`, or
`.name::<..>(..)` whose list holds no fragment. A fragment in the list
may close it and name another method, so `x.store::<$($t)*>(..)`,
`x.$method(..)` and `x.store $($f)* (..)` have no name: each ordering
directly in such a group is a site with no `op`, which `check` refuses
with a row (`step`) and without one (`unrowed site`), and an `S::NAME`
mention there leaves its constant unread. Write the method and its
generic arguments without a fragment.

In a `load`, `store`, `swap`, `fetch_*`, compare-exchange or
`fetch_update` call whose own level holds a fragment no ordering is a
site: every ordering directly in the group, and directly in the body of
a repetition that stands there, is a `spelling` refusal,
`Ordering::X in a M call whose arguments the matcher cannot split
beside the macro fragment on line N`
(`x.store(v as $t, Ordering::Release)`,
`x.store(v $(, Ordering::Release)*)`). A strength constant's `S::NAME`
mention there leaves its constant unread. A call of another name is
read as without the fragment. A fragment inside a bracket group is that
group's own: `f($($a),*)` and a cast in parentheses leave the call's
group as it is. The remedy: take the fragment out of the call's own
level, by a `let` ahead of the call or by parentheses around the
fragment's expression that leave the ordering directly in the call's
group (an ordering inside the parentheses is a site with no `op`), or
write a function that holds the atomic call
and the ordering and takes the value. An ordering passed to a function
of another name is a site with no `op`.

An outer attribute directly in such a call's level, a `#` directly
ahead of a square group, may make the compiler drop its argument
(`x.compare_exchange(#[cfg(..)] spare, a, b, Ordering::AcqRel, Ordering::Acquire)`
is a call of four arguments where the predicate is false), so every
ordering directly in the group is a `spelling` refusal, `Ordering::X in
a M call whose arguments the matcher cannot count beside the attribute
on line N`. Put the attribute on a `let` ahead of the call.

The tokens of a constant's item are a constant only at the file's top
or directly in a brace group, with no repetition's body around them. In
a parenthesis or square group, in a repetition's body and in a group
inside one, the ordering is read as any other. A path that a
fragment builds may be a mention of a strength constant, so
a path to the constant `NAME` with a fragment or a repetition among
the entries of its qualifier (`$any::NAME`, `$($q)?::NAME`, `<$t>::NAME`) leaves
`NAME` unread, and `S::$any`, or such a path to a fragment, leaves
every constant of the file unread. Write the
mention out. A qualifier whose fragment stands ahead of a generic list
(`$q::<u8>::NAME`), a fragment inside a parenthesis, square or brace
group of the qualifier's list (`<($s)>::NAME`) and a `::` inside a
repetition's body
(`$($s::)?NAME`) are not read as mentions. A `>` directly ahead of the
name's `::` that pairs with no `<` counts as the close of a list where
a fragment stands ahead of it in its statement, since the fragment may
hold the `<`: `let _ = $seed + 0 > ::core::primitive::u64::NAME;`
leaves `NAME` unread; write the path in parentheses. A matcher's tokens, the group ahead of an arm's `=>` in a
`macro_rules!` definition, are matched and not emitted, so a path a
fragment builds there is no mention and a literal there no candidate.
A group ahead of `=>` anywhere else is read as code.

An assertion with a fragment directly in its group gives no message
literal, as the `reference` entry below states: put the fragment in
parentheses. A string literal that stands directly in a parenthesis
group directly behind a
fragment's name or a repetition's operator, or directly in a group behind `!`
and either of them, or in a repetition's body there, is a candidate whatever the fragment stands for,
so an operator's fragment (`"left" $op ("shared")`) and a repetition
ahead of a unary `!` (`true && $($b &&)? !("m" == "n")`) give
candidates too: keep an assertion's failure text out of such a group; a
literal inside a further group of it (`v.$m(("m"))`) is no candidate. What no rule here reads: a fragment that stands for a
whole ordering or a whole mention (`Ordering::$v`, `x.store(v, $o)`,
`x.load($o)` given `S::NAME`) is no site, no mention and no refusal,
and where its macro is invoked from another file nothing reads what it
is given; a macro or a method that a metavariable expression names
(`${concat(pan, $tail)}!(..)`, an unstable feature) gives no candidate
literal; an argument under `#[cfg(test)]` is blanked before the group
is read; and a call passed as tokens to another macro is read as it is
written.

A `<` behind `for` opens a
binder's list; a `<` where an operand may start opens one only where its
`>` has `::` behind it, as does a `<` directly behind a lifetime
(`as &'a <Pair<u8, u16> as Tr>::Out`), a label behind `continue`
apart, since `continue` takes no operand; a `<` inside an open list opens a nested one; and
every other `<` is an operator, as are the `<` of `<=` and of `<<=`, both
of `<<` behind an operand, and a `<` behind `_`. A list closes at the `>` entry
that pairs its `<`, and the arrows `->` and `=>`, one entry each, close
none; it ends unclosed at `=>`, at `;`, at a comma directly behind its
`<`, at a comma directly inside it where it opened behind anything other
than `::`, `for` or a name, and at the group's end, and its `<` is then an
operator. A `|` where an operand may start, judged in front of the outer attributes (`#[..]`) directly
before it, and outside a pattern (from `let` or a loop's `for` to the next comma or an `=` other than that of `..=`),
opens a closure's parameter list, which the next
`|` of the group closes where no `=>`, `;` or `if` of the group stands
between the two, `||` being an empty one; a `|` with no such closing `|`
is an operator; where `->` follows the
list, the return type passes over each angle list whole to the first `{..}` group, the closure's body,
or to the closing `|` where a list ends unclosed; no comma among
them splits an argument. Where an outer attribute stands between a cast's
type and a `|` that a later `|` closes by the rule above, the pair is
read as a closure's list, behind a `>` that closed a list and behind the
never type alike (`as Word<u8> #[a] |a, b| c`); with no closing `|` that
`|` is an operator.
Every other `|` is an operator, and `||` behind
an operand is one. A method's turbofish is passed over where its `<`,
behind `::`, closes at the entry directly before the call's group. The
one ordering of a `load`, `store`, `swap`
or `fetch_*` call other than `fetch_update` is its last argument: an
ordering directly in the call's brackets before it is no site, nor is one
whose call's group ends inside a list behind `::` or an `as` path that
opened behind it, and an
`S::NAME` mention there leaves its constant unread. The `op` of a strength constant, a
`const NAME: Ordering` item, comes from each `S::NAME` mention in its
file's scanned production text: the mentions must all sit in atomic calls
of one op, and a mention behind `$` (`$S::NAME`, `$ S::NAME`) leaves its constant unread. A mention names the constant where the two names are equal
once each U+212A is read as `K`; a mention whose name and the constant's
both hold another character outside ASCII and differ leaves the constant
unread, pin or none. A constant with no such mention takes its op from `EXTERNAL`,
a pin kept by hand and keyed by the defining file and the constant's
name: `RELOAD` of `storage/credit.rs` reaches `record_credits` in
`storage/lease.rs` as `S::RELOAD`, and both of its `credit::credits` calls
load with it. A pin names its constant by the comparison a mention
takes: the two names are spelled alike, or are equal ASCII names once
each U+212A is read as `K`, in the pin as in the declaration. A pin's
name is written without the raw prefix `r#`. The reader cannot tell
two names apart, or as one, where they differ and each holds a
character outside ASCII other than U+212A, since the compiler compares
identifiers by a normalized form that the reader does not compute. A
pin may name the constant where the reader cannot tell its name from
the declaration's, and where the pin is written with `r#` and the name
behind the prefix names the constant or may name it; a pin written
with `r#` gives no op of its own. The constant reads the op of a pin
that names it where every pin of the file that names it or may name it
has that op, and is unread otherwise. So two pins of one file whose
names each hold such a character and differ are told apart by no rule,
and each constant of the pair is unread where their ops differ. Any
other constant with no mention is unread. The row's
`op` must agree with the one the matcher reads.

A row holds `id`, `path`, `find`, text that occurs exactly once in the
file's production text, covers no text of a test-only element and holds
exactly one site, `replace`, the `find`
after one step, and `op` (`load`, `store`, `rmw` or `fence`). It may hold
a GenMC `binding` and a `twin` list. Each twin entry names a `lane`
(`loom`, `genmc` or `rc11`), a `test` and `steps`, the positive number of
steps by which that existing control weakens the same site; only a
one-step twin predicts the row's own result. A row holds exactly one
disposition:

- `kill`: a nonempty list with at most one entry per lane, each `lane`
  (`loom` or `genmc`), `tests` and `failure`, recording that the named
  tests failed with `failure` under the row's plant;
- `survives`: `reason` and `passed`, a list of `lane` and `tests` entries,
  with no `failure`, that passed under the plant, empty when no model run decides the site;
- `unrun`: `needs`, a list of `lane`, `tests` and `failure` entries naming
  the runs that decide the row and a failure each would count as a kill,
  or an empty list beside a `reason` that states why no model run decides
  the site.

The rows whose sites no model run decides are those of `UNMODELED`, a pin
kept by hand and keyed by row id. Only they may hold an empty `passed` or
`needs`; every other row names at least one run.

A `kill` or `survives` row records the `revision`, the 40-hex-digit
commit, of the run that set it. A row without a binding names its
enclosing item in `scope`, given as a binding's `scope` is: the nested
item headers, an `impl` header for a strength constant. An item's body is
the first `{` block after its header, and a `;` before that brace ends the
search, so a header whose signature holds a `;`, such as `[W; N]`, is
named through its return type. A header that is empty once comments
and white space are normalized names no item. The site must lie in
the body at its own place, so a matching statement elsewhere in the
text does not stand for it, and neither does another item whose body has
the same text: where two items have one body text, a row scoped to the
first whose site stands in the second is refused. A bound row's enclosing item is its
binding's production scope, and its `find` holds the binding's call. A
bound row whose binding has an empty production scope list, or none,
passes the enclosing-item check; its file and call are still checked. The
binding guard of the GenMC judge holds that call to its scope.

A loom test's model source is the module file its path reaches from
`crates/kestrike/src/mod.rs`, its declarations read as the scope rule
below reads them. Each module the path names, compared without `r#`, is
counted among the module items of the file the walk stands in, under the
inline modules the walk has entered: the places its path attributes
reach, its bare file and its inline module, which counts once however
often it is declared. The lookup counts the declarations among a
module's items: the file's top and the bodies of the inline modules that
stand there. An inline module keeps the walk in its file, and its children
load from the directory its name adds; a file ends the inline prefix. A
macro invocation that starts an item of the module the walk stands in,
the file's top or the body of an entered inline module, is opaque unless
it is cleared as below: an opaque invocation may declare a module that
the file's tokens do not show. An invocation is a name, `!` and a group,
whatever path names it (`a!`, `a::b!`, `::core::a!`, `$crate::a!`),
where the name is raw or no strict or reserved keyword of edition 2024
nor `_`, and each earlier name of its path is raw, `crate`, `self`,
`super`, `Self` or no such keyword. It starts an item where its path opens
the module's entries or stands behind a `;`, a group of any bracket or a
doc comment, so behind an outer attribute it starts an item. Behind any
other token it stands inside an item, as in `const X: T = m!();`,
`type A = m!();`, `impl Tr for m!() {}` and `impl Tr for ::m!() {}`,
where the path `::m` stands behind the keyword `for`. An invocation inside a
function body or another block of code is no item of the module, and a
`macro_rules!` definition is no invocation: the lookup reads no
definition. An item invocation is cleared where its own tokens hold no
`mod` at any depth and its path, written out in full, is
`::core::compile_error`, the one path of the lookup's list; every other
item invocation is opaque, `thread_local!`, `include!` and a macro of
the file among them. A module counted once is followed only where every
item invocation of the module the walk stands in is cleared. A module
that nothing declares directly inside an entered inline module ends the
walk in the file it stands in where every item invocation of that inline
module is cleared. Where one item invocation alone is opaque, it ends the
walk there under four conditions: the module is the last of the test's
path; the invocation's group holds as its direct entries `mod`, a name
equal to the module's once U+212A reads as `K`, and directly a brace
group in which every `mod` stands before a name and a brace group; a
name stands directly behind every `mod` among the invocation's tokens,
at any depth, a name being raw or no keyword of edition 2024 nor `_`;
and each
`mod` there before a like name has that brace form, a like name being
one equal to the module's once U+212A reads as `K`, or any name outside
ASCII where the module's is one. The items of the crate root are those of
`crates/kestrike/src/mod.rs` and of `lib.rs` beside it, the root of the
library target. Every loom test is built from the library target
(`cargo test -p kestrike --lib` in the loom lane and in this tool's
runs), so `worker.rs`, the root of the `sim_worker` test target, bears
on no module of that tree. In `lib.rs` the one item invocation that
reads exactly `::core::include!("mod.rs");` is cleared, and every other
item invocation of it counts with those of `mod.rs`. A module counted
once at the crate root is followed only where `lib.rs` can be read and
holds that include once and no other opaque item invocation, and no
module at its top has a like name. A test named at the crate root has
`mod.rs` as its model source only where `lib.rs` can be read, holds
that include once and no other opaque item invocation, and holds no
function item, `fn` before a name, among the entries at its top: a
function written in `lib.rs` itself may be that test, and the lookup is
handed no name to compare. A function pointer type (`fn(..)`) is no
function item.
The item invocations and declarations of `mod.rs` do not bear on such
a test, whose path names no module. A module that
`lib.rs` alone declares has no model source: the lookup counts the
declarations of `lib.rs` and follows none. The lookup evaluates no
`cfg` in `lib.rs`
either: the declaration `lib.rs` holds under `cfg(any())` is a
declaration and no invocation, and it counts by its name. A `lib.rs` that
the token reader refuses ends the lookup as a module file does. The
cleared path is compared as written, so
the lookup takes `::core` for the standard crate, under a root's
`extern crate .. as core` and a dependency renamed to `core` alike. An
invocation counts under any `cfg`, which the lookup leaves unevaluated.
An invocation whose tokens hold `mod name { .. }` in the form above is
taken to emit that inline module. Attribute and derive macros on an item
are left unread. The lookup gives no model source
for a module counted once beside an opaque item invocation of the module
the walk stands in, for one nothing declares under an inline module
beside opaque item invocations other than the one above,
for a module counted more than once, for one nothing declares at a
file's top, for one whose path attribute holds
an escape, for one with a direct path attribute whose value is other than
one unsuffixed string literal, for one whose first direct path attribute
follows a `cfg_attr` path to another target, for one whose declarations
spell their first direct path attributes two ways,
for a name holding `/`, for a name outside ASCII where the file declares
another such name beside it or one equal to it once U+212A reads as `K`,
and for a file below an inline module that a path attribute names or
below a module file that a bare declaration loads and whose top holds an
inner path attribute. The lookup reads the declarations of each module
file in which a module of the path remains to be found, the model source
included where the test stands in its inline modules: one that the token
reader refuses ends the lookup with its line and the token reader's
reason, which `check` lists as a `scope file` refusal and `run` prints as
it exits 2. A file the lookup reads, a module file, `lib.rs` or the model
source, that holds a carriage return with no line feed behind it ends
the lookup the same way, with the line of that carriage return. A file
reached with no module of the path left is the model
source, returned with its declarations unread; at the crate root that
file is `mod.rs`, under the conditions on `lib.rs` above. A path attribute's target
is followed from the module file's own directory at the file's top, and
inside inline modules from the directory a bare child of the innermost
one loads from. The target is first held to the checkout, a missing
entry judged by the path's text, and a target refused there ends the
lookup as a path outside the checkout whatever stands at its entries.
Each link is followed before
the `..` after it, as the compiler opens the path where each component
that a `..` cancels, and each link before the file's own name, is a
directory once its links are followed, and the
module's children load beside that path. Where a `..` follows a missing
component, a regular file, a dangling link or a link to a file, where a
link before the file's name leads to no directory, or where the target
ends in `/`, `.` or `..`, the
compiler opens no file and the module has no model source. The
model source is named as the compiler records it and a panic prints it:
the directory joined with the target as written, each `..` kept. A GenMC
case's kernel file is the one file of the kernel package named
`<family>_kernel.rs`, the family being the leading lowercase letters of the
case name; `check` and `run` find it by the same rule.

An included file is classified by the declarations that load it and by
the standing of each module file that holds one, read up to the crate
root: `mod.rs`, `lib.rs` and `main.rs` of `crates/kestrike/src`, which
stand as production. A bare `mod name;` loads `name.rs` or `name/mod.rs`
from the directory its module file's declarations load from: the crate's
source directory for a root, `D` for `D/mod.rs`, `D` for the sibling
`D.rs` that a bare `mod D;` loads, and its own directory for a file a path
attribute loads. A `#[path = "..."]` on a `mod` item loads that path from
the module file's own directory, each link followed before the `..` after
it, and loads nothing where a `..` follows a component that is no
directory once its links are followed, where a link before the file's
name leads to no directory, or where the target ends in `/`, `.` or
`..`. A declaration whose path crosses a
link loads the file the link leads to, and the module's children load
beside the link's name. The classification excludes a file only where
its search by name accounts for every way the compiler could load the
file. It reads the tokens of every `.rs` file under
`crates/kestrike/src` once, and while that directory holds one of the
constructs below no file is excluded: every file the declarations found
would exclude counts as production, and the report names the first
construct, by path and then by line, under `stop`. A link is named by
its own path; a path attribute that names it is no construct by that.
That reading of the `.rs` files holds a link whose name ends in `.rs`
to the checkout and reads no file through it; the file it leads to is
read only where the listing gives it under its own name as a regular
file whose name ends in `.rs`. So a path attribute in the text behind
such a link names no module file to search: a file that only that text
declares is refused as declared by no module file, and so is a file
below a module file that only that text names, while the link's stop
stands. An `include!` that names such a link is a construct at the
including line, unless it is the root's `::core::include!("mod.rs");`,
which the list below exempts. All that holds for a link at a name no
search for a declaration opens. The search reads through a link at a
name it opens (a root, the `mod.rs` or the sibling file of a searched
directory, a file there whose name a path attribute gives), and the
declarations of the text behind it count.
In a source the token reading does not read, the construct is what
keeps it from being read, at its line or, for a file that cannot be
read, by its path alone, whatever else the source holds. The
constructs: a symbolic link under `crates/kestrike/src`, whatever it
leads to, and a link at `crates/kestrike/src` or at a directory above it
in the tree, which leaves the sources unlisted; a directory that cannot
be listed, which is one whose listing is refused for want of
permission, one that holds an entry whose type cannot be read, and
`crates/kestrike/src` itself where, once its path is held to the
checkout, its status cannot be read for another reason than a missing
entry; a directory that cannot be searched, which is one that lists an
entry whose name ends in `.rs` and refuses the lookup of that entry for
want of permission; a listing that fails for another reason ends the
check with exit 2;
a `.rs` file that cannot be read, that holds a carriage return with no
line feed behind it or that the token reader refuses; a macro, its
definition or an invocation, whose tokens hold `mod` or a path
attribute, and the keyword `macro`; a `mod` keyword outside a macro's
tokens that starts no module declaration, as among an attribute's
arguments; a module declaration whose name holds a character outside
ASCII; an attribute whose tokens hold `path` and `=`, at any depth of
the file's tokens, a macro's included, in another form
than `#[path = "..."] mod name;` with a cooked literal that holds no
escape (a `cfg_attr` that holds them in its list or in its predicate, a
raw literal, a comment inside the attribute, an attribute on an inline
module, a second one on an item); an attribute of that one form
where it stands inside an inline module, where its target's name does
not end in `.rs`, or where its target stands outside
`crates/kestrike/src`; an `include!`, unless it is
`::core::include!("mod.rs");` at the top of a file directly in
`crates/kestrike/src`, or its one argument is a cooked literal with no
escape that names, from its file's directory and with no `..`, a `.rs`
file under `crates/kestrike/src` whose tokens hold no `mod` keyword and
no attribute with `path` before `=`; and, in a file under
`crates/kestrike/src/bin`, where Cargo builds a file as the root of a
binary, a module declaration with no body, an attribute with `path`
before `=` or an `include!`. One binary root is exempt from that last
construct and from the construct of a target outside
`crates/kestrike/src`: a file directly in `crates/kestrike/src/bin`
whose top, doc comments aside, holds `#[path = "FILE"] mod name;` with
no other attribute and no visibility, and `fn main()` with no parameter
whose body is the one call `name::main()`, with empty parentheses, and
nothing else; `main` states no return type, `-> ()` or
`-> std::process::ExitCode`, and nothing else stands between its
parameters and its body. The exemption
holds while the check, on each run, follows that declaration through
every file it reaches and finds no load that returns into
`crates/kestrike/src`. No root is exempt where a file under
`crates/kestrike/src` that the check reads holds the word `include`
directly before `as`, directly behind `::` and not before `!`, or among
the tokens of a `macro_rules!` definition: the library can then hand
the macro to the binary under words no reached file spells. The word as
a local, a field or an argument there counts for nothing. A
reached file holds none of the constructs above that are read from a
file's tokens, no `include!` at all and the word `include` in no other
place, where a `use` can give the macro another name and another macro
can be handed the word; `include_str!` and `include_bytes!` are other
words. A reached file calls no macro but one of the standard library's
that load no Rust source (`assert`, `assert_eq`, `assert_ne`, `cfg`,
`debug_assert`, `debug_assert_eq`, `debug_assert_ne`, `eprintln`,
`format`, `format_args`, `include_bytes`, `include_str`, `matches`,
`panic`, `println`, `todo`, `unimplemented`, `unreachable`, `vec`,
`write`, `writeln`), by its bare name, in a file that defines no macro
of such a name and whose `use` items hold neither such a name nor `*`.
The check resolves no name as the compiler does: a macro of another
crate and a macro the tree defines each keep the root's construct
there, since the call could load a source. An attribute or a derive
that another crate implements is not read. Each of a reached file's
module declarations with no body stands at its top
and is followed, under a `cfg` as without one: a path attribute to its
target from the file's own directory, and a bare `mod name;` to the one
of `name.rs` and `name/mod.rs` that exists in the directory that file's
bare declarations load from; a lookup of either that fails for another
reason than a missing entry or a component that is no directory leaves
that unknown and keeps the root's construct.
Each file followed is a regular file, with a name that ends in `.rs`
where a path attribute names it and no symbolic link at any component of
its path, stands outside `crates/kestrike/src`, is reached by one
declaration alone among those that root reaches, and can be read. Two
exempt roots can each reach the same file. Neither the root nor a file
it reaches is one of the files the kernel package includes from outside
its own directory, which are the files the check classifies; a file
inside the package's directory that a root also reaches is held against
nothing. The check compares these paths as texts, so it holds the root,
each file followed and each file the kernel package includes from
outside it to the names its directories list, component by component:
on a file system that folds case `SRC` opens `src` under a spelling no
listing holds, and a directory that cannot be listed spells nothing. A
file followed is held so by its path as its declaration writes it as
well: each name the load traverses, one that a later `..` leaves again
among them, while `.` and `..` are steps and are looked up in no
listing. A
file the package includes is held against the reached files by the
lookup of its whole path. Where that lookup finds no entry, or a
component that is no directory, the file is none of them and is held
against nothing, whatever the listing of one of its directories says.
Where it fails for another reason nothing is known, and every exemption
is undone. An entry that stands is compared by the place its links lead
to and by the names its directories list.
Where one of these fails,
the root's construct stands as it does for every other binary root, and
the check exits 1 where the catalog lacks a file the stop makes
production. Where the failure lies with a file the kernel package
includes, a reached one or one that no listing spells, every exemption
is undone together, and the stop the report names is the first
construct with none lifted: with two exempt roots it can name the root
whose files the package does not include. One failure gives no
stop: in each reached file whose tokens the check
reads, a path attribute whose target leaves the checkout ends the check
with exit 2, as a crate source's attribute does, whatever else that
file holds, a carriage return with no line feed behind it among it. A
reached file that the token reader refuses has no attribute placed and
keeps the root's construct. An attribute inside an inline module is
placed from the directory the compiler gives it: the inline modules'
names below the directory the file's bare declarations load from, and,
for an inline module that holds a path attribute of its own, that
attribute's text joined to the directory the module stands in. Where
such a module's attribute is no single plain literal, the attributes
below it are not placed and the root's construct stands. The check reads the reached files one at a time and ends at
the first load that keeps the root's construct: it reads no file behind
that load, so a target that leaves the checkout there is not found and
the root's construct stands. Where one reached file holds such a load
and another such a target, the order the check reads them in decides
which of the two it meets; no order exempts a root whose walk did not
reach its end. An ordering in a reached
file is no site: the scoped files are those the kernel package includes.
A macro that another crate defines and whose expansion declares a
module is not read in a file under `crates/kestrike/src`; in a reached
file a call of it keeps the root's construct, as stated above. The stop is coarse: one such construct anywhere
under `crates/kestrike/src` ends every exclusion until it goes. Inside inline `mod` blocks both load from
the declaring directory extended by the blocks' names. Such a
declaration can stand in a module file of any directory above the
included file's own: the module files that load from the file's
directory, the roots and the path holders are read first, and until they
give a production standing the module files that load from each
directory above it, up to the checkout's top, are read for a
declaration inside inline modules; a path attribute found there is
refused as a declaration from another crate source. For a module file
that reading goes on until a bare declaration gives it a production
standing, since a path attribute loads the bare declarations of a file
not named `mod.rs` from another directory than a bare declaration of that file does. A module file's
standing is the standing its own declarations give it, and only a module
file with standing gives one: a live declaration passes its module file's
standing on, a declaration inside a test-only item of a production module
file excludes, and an excluded module file excludes. A lookup of a
module file whose own search is in progress gives no standing; the
other declarations of a file still pass a standing on. A standing
found from such an empty answer, by its own search or by one that
search started, is used once and found again when it is next asked
for. A declaration that a `cfg` disables counts as a declaration here.
Two bounds end the classification with exit 2 and
`unreadable kernel package: `. `module files chain more than 400 deep at
FILE` ends it where a lookup needs FILE's search with that many open, each for a
file the next declares; a standing kept from an earlier search ends a
chain where it is read, so a longer chain of declarations can pass.
`module files declare each other in more than 10000 searches at FILE`
ends it where more searches than that, counted over all the files the
package includes, used such an empty answer; a search of a file below
module files that declare each other counts too. There FILE is the file whose
search passed the bound and need not be one of those that declare each
other. For the first, shorten the chain of module files from FILE down
to the included file, each declaring the next; for the second, take out a declaration that closes a circle among
the module files that declare FILE, such as a path attribute of one
file that names a file declaring it. A path attribute
counts in a root, in a module file whose bare declarations load from the
included file's directory, and nowhere else: a declaration from another
crate source is refused. The crate sources searched for path attributes
are those whose committed text holds one, a binary root aside while the
exemption above holds for it: its attribute then names no file to
search. A module file of the
directory that the token reader refuses names no file to search; a path
holder is read by the token reader where one of its names leads to a
file the classification reads or to one outside the checkout, and a
holder it refuses there names nothing. A carriage return with no line
feed behind it stands for the token reader's refusal in both: such a
module file names no file to search, and such a holder names nothing.
The file is production when a
chain of live declarations from a root loads it, and excluded when every
chain that loads it passes a test-only item. Declarations are read from
a module file's tokens as the compiler's lexer yields them: outer
attributes and doc comments in any order, an optional `pub` followed by
an optional parenthesis group, `mod`, a name and `;` or a brace group,
among the direct entries of one group; the classification reads them
inside blocks of code as well, and never among an attribute's arguments.
A path attribute of a `mod name;` is `path = "..."` with a cooked or raw
string literal that carries no suffix, or such an item behind the first
comma of `cfg_attr`, at any depth of `cfg_attr`; `path` and `cfg_attr`
may be raw identifiers. A `path` before the first comma of a `cfg_attr`
stands in its predicate and is a configuration option: the declaration
under it is a bare one. The classification reads the predicate of the
outermost `cfg_attr` so, and refuses a module file that holds `path`
and `=` in the predicate of a `cfg_attr` inside another. The search for
path holders, the include scan of a kernel source and the scan of a
scoped file's production text still count `path` and `=` in a predicate
as a path attribute. A cooked target
with a backslash is refused as an
escape. A `mod name;` that a direct
path attribute names loads no bare file; one whose path attributes all
stand under `cfg_attr` loads its bare file as well. For the
classification, a file loads from a path attribute where the first direct
cooked one pairs with its declaration by the pattern of the scope rule,
other outer attributes and a visibility between them; the module file is
refused once where it holds any other path attribute. The lookup above
holds every path attribute of a declaration to the checkout but one with
an escape. Among
the tokens of a macro, the group behind a name and `!` or behind
`macro_rules`, `!` and a name, a path attribute or a `mod` keyword loads
nothing. A module name may be a raw identifier. A module file is refused
where it declares a module whose name, or the name of an inline module
around it, holds a character outside letters, numbers and `_`, or U+212A.

`check --record FILE` takes the compiler's record of a build of the
kernel crate's library: the dependency file rustc writes beside the
library, `kestrike-<hex>.d` in the `deps` directory of a Cargo target
directory. The record speaks against an exclusion and for none. For each
file the classification excludes, `check` refuses the file once as a
`scope file` where the record lists it, since the library's build read
it. A file the record does not list keeps the classification's answer,
and a file the classification counts as production is not looked up.
Under a `stop` no file is excluded, so an accepted record adds the
report's `record` member and no refusal there. The record is read
before any other input, and a record `check` refuses ends it with exit
2 whatever the tree holds.

The record's form is one rule for each output of the build, the output,
`: ` and every file the build read, then one line `<file>:` for each of
those files, with a space in a source file's name written `\ `, and lines
that start with `# ` or are `#` alone.
`check` takes the files from the `<file>:` lines, so each name stands on
its own line, and requires each output's rule to be the output, `: ` and
those names joined by single spaces; it refuses a record whose lines
disagree, as a name that holds a line feed makes them, a record whose
output path itself holds a colon and a space, and a `<file>:` line whose
name holds a space with no backslash ahead of it, as rustc's unstable binary
dependency information writes an external code generator's path. `check` takes a
record only where one output is named `libkestrike-<hex>.rlib`, the
library as a build writes it: a test build links an executable and
`cargo check` writes metadata alone, so the record of either is refused,
as is the record of a crate whose library has another name. That name
shows the crate's library name and the kind of output: a library built
with `--cfg test` among its flags, a test build whose output carries
the library's name, and the library of another package or another
checkout under that name each leave a record `check` cannot tell apart,
so the caller vouches for the package and the checkout, as it does for
`cfg(test)`. The record also
lists a file the build read as text or bytes, by `include_str!` or
`include_bytes!`, as it lists a compiled module, and `check` refuses an
excluded file of either kind.

FILE may stand anywhere, read against the working
directory `check` starts in: `check` trusts the file its caller names,
opens it once, requires a regular file of at most 16777216 bytes and
reads it through that one descriptor. A listed path is read from the
checkout's top, where Cargo starts the compiler, and is taken by the
place it leads to, each link followed; the reading of the record opens
no listed file and reads names, link targets and file status. A path
whose text starts with `crates/kestrike/src/` is inspected, and so is
every other path whose text, each `..` taken by name from the top, stays
inside the checkout. A path whose text leaves the checkout is inspected
where its place, each link followed, stands under the place the top
leads to; a place is what the C library's `realpath` gives. Where the
path has no place, or a place outside the top's and no status, as a
path with `..` behind a directory that cannot be searched has, it is
inspected where the longest leading part of
the listed path that has a place, the directory of the entry at
which `check`'s reading of the path's links stopped, or the spelling
that reading ends with where it reaches the path's end, stands under the
top's place,
itself or with the names behind it taken by name. A path that has a
status, each link followed, and no place is inspected too. Such a path is also
inspected where it passes a link whose own modification time is later
than FILE's, or cannot be read, and whose directory stands under the
top's place, and where `check`'s own spelling of the path passes the
kernel's path length limit. No other path is
inspected, though `check` asks the status of each leading part of every
listed path, so names and link targets outside the checkout are looked
up. An inspected path the
kernel cannot give a regular file for makes the record stale. A path whose text
starts with `crates/kestrike/src/` ends the check with exit 2 where it
leaves the checkout, by `..` or through a link, where it ends in a link
loop, and where it holds a name the reader's own walk of its names
cannot inspect, as a name past the system's length limit. A path whose
names that walk follows and whose status the kernel then refuses, other
than a loop or more than 40 links, which end the check, makes the
record stale, as one with `..` behind a directory that cannot be
searched does. Paths are compared as text once their
links are followed, so on a file system that folds case a file the
record spells in another case than the classification is no match, and
a path spelled in another case than the top is outside it by its text.

A record is stale where an inspected path, read by
the spelling the record gives it, is a file with a later modification
time than FILE's own, is no regular file or cannot be inspected, as a
source removed since the build cannot, or passes a link whose own
modification time is later than FILE's: the path's last name, a
directory of the path and a link inside another link's target each
count, up to the 40 links the kernel follows for one path. `check`
learns the links from the kernel: it asks the status of each leading
part of the path as listed, from the first name to the whole path,
without following that part's last name, and reads a link's target in
the link's place, from the link's directory, so `check` asks the
kernel for every name it can spell,
each `..` among them; a link of procfs whose target text is no path is
one the kernel follows and `check` cannot. A relative path is asked from the top as its
caller gave it, and an absolute path spelled under that top from its own
leading part as the record spells it; every
other absolute path and an absolute link target are asked from `/`. A
link in the top's own path is therefore the caller's and is not held
behind a path listed under the top, and it is held where an absolute
link target or another absolute path passes it. The record is also
stale where the kernel refuses a leading part of an inspected path its
status or a link its target, a directory outside the checkout that can
no longer be searched included where the names behind it lead back
under the top, where the path passes more than 40 links,
and where the C library's `realpath` gives the top no place. `check`
reads a path's links through a spelling of its own, the listed path
with each link replaced by the link's target, and that spelling can
pass the kernel's path length limit where the listed path does not,
behind long link targets or behind a listed path near the limit: where
`check`'s own spelling of a path passes that limit, the path is
inspected and the record reads stale. A
stale record is not used: the
check gives the classification's answer, and the report names the first
such path. The time compared is FILE's own, so FILE is the file rustc
wrote or a copy that keeps its time; a copy made later reads as fresh.
A link made under another name before FILE's time and renamed into
place keeps its earlier time, as a file so renamed does, so the rename
alone leaves the record fresh. `check` reads the tree as it stands: a
writer that changes it during the check is outside what the record
decides.
These times are all `check` knows of the record's freshness. The
rest is Cargo's: `check` does not see the variables the record names
under `# env-dep:`, the crates the library depends on, a manifest the
record does not list,
the profile, the features or the toolchain, and the record's time is
later than the compiler's start by a part of the build, so a file
written inside that interval reads as older. The refutation holds for
the target the record was built for, such as 64-bit Linux, and for the
features of the unit that left it, so a file absent from the record is
not thereby test-only. With no `--record` the result is the
classification's alone. The case of the tools crate that runs `check`
on the checkout passes the file the variable `WEAKEN_BUILD_RECORD`
names as `--record`, and runs with no record where the variable is
unset. The `workspace` lane of `scripts/rust-lane.sh` sets that variable
for its suite's run to a copy, with its time kept, of the dependency
file beside the library that the artifact message of its own `build`
step names. The case resolves the variable's value before `check`
starts: a relative value against the case's own working directory, the
tools crate's directory where Cargo starts it, and an empty value to
that directory, which `check` refuses with exit 2.

`check` refuses, each by name:

- `unrowed site`: a site that no accepted row's `find` holds; `site rows`:
  a site whose rows are not one per step;
- `find`: a `find` that does not occur exactly once in its file's
  production text, whose one occurrence covers text of a test-only
  element, or that holds other than one site;
- `step`: a `replace` that is not its `find` after one step for its `op`,
  an `op` the matcher reads otherwise, or a rowed site whose `op` the
  matcher cannot read;
- `spelling`: in a scoped file's production text, an ordering variant
  outside an `Ordering::` path, an ordering before the last argument of
  a `load`, `store`, `swap` or `fetch_*` call other than `fetch_update`, an
  ordering directly in the own level of an atomic call that holds a
  macro fragment or an outer attribute,
  a test-only element that `analyzed` lists
  as cut, a glob import of `Ordering`'s variants, an
  `Ordering as` rename, a fence path named outside a call, a fence called
  as a method, a fence callee the matcher cannot delimit, a `$fence` call
  outside a `macro_rules!` body, a macro holding a `$fence` call that is
  never invoked, is invoked among another macro's tokens, whose
  invocations pass another fence, that is not one arm
  `($name:ty, $fence:path) => {..}` or that an invocation does not
  directly follow, or a macro that receives `std::sync::atomic::fence`
  and holds no `$fence` call;
- `scope file`: a scoped file or a model source that is no Rust, once for
  each file, with its line and the token reader's reason; a Rust source
  whose tokens `check` reads and whose bytes hold a carriage return with
  no line feed behind it, once for each file, with the line of the first
  one, as the paragraph on line ends below states; a scoped file,
  or a module file read for its live declarations, that the token reader
  and the test-only reading lex differently, once,
  with the line of the first span or token that differs, or whose first
  `#!` line, which the token reader drops, the test-only reading blanks or
  cuts, at line 1 ahead of any other difference, or a span of the
  test-only reading crosses, at line 1 where no other difference stands;
  a quoted literal differs where no span of the test-only reading equals
  its range from its quote or raw opener through its closing quote and
  hashes;
  a production file the kernel package includes by `#[path]`
  from any of its Rust sources, one named `.rs` included, that `files` lacks, a listed file the package does not include as
  production, a listed file that cannot be read, a file the package
  includes from outside the repository, an included file that no module
  file declares through declarations that reach the crate root or that
  only a path attribute outside its module files and the crate root
  declares, a module file that cannot be read, a module file that the
  token reader refuses, a module file holding
  a path attribute the scope rule cannot read, a module file declaring a
  module whose name or inline module holds a character outside letters,
  numbers and `_`, or U+212A, or a path attribute or a
  `mod` keyword among a macro's tokens, a live path attribute of a
  package source that the shared include scanner misses or a match of
  that scanner outside live code, an include path holding an escape, an
  include inside the package that is no Rust source the scan reads, the
  name `include` in a package source's code, or a scoped file whose
  production text names `include` or holds a path attribute or a `mod`
  keyword, whether it declares a file or opens an inline module (the raw
  identifier `r#mod` is a name); a source of the kernel package that the
  token reader refuses, whose `check!` sites read by tokens differ from
  the pattern scan's in message, line or count, or where one of the two
  readings credits a message the other does not; a path attribute that
  one of the tokens and the shared include scanner reads and the other
  does not, or that the two read a different number of times with one
  text on one line; and, where the token comparison reads at least one
  source of the package, a GenMC case whose `expect` is other than
  `positive` whose `file` is no source the token comparison reads, or
  names a file whose name another compared source shares; a file the
  classification excludes that the record of `--record` lists; the
  report lists the files declared only in test-only items under
  `excluded`; a module file on a loom test's path that the token reader
  refuses is listed once, the comparison of the entry's `failure` with
  message literals waits for the run after the file reads, and the
  entry's other refusals show in the same run;
- `reference`: a `binding` absent from `verification/genmc/expected.json`,
  bound in another file, holding no call or scope or a call that is empty
  once comments and white space are normalized, or whose call the row's
  `find` lacks; a twin list that is no list of entries, a twin whose `test`
  is no twin of its `lane` (a loom control of a loom record of
  `verification/obligations.json`, a GenMC violation case, a `Sometimes`
  litmus test) or whose `steps` is no positive integer, or a lane named
  twice; an entry test that its lane does not hold as positive (for `loom`
  a test a loom record lists under `tests` and no loom record lists under
  `controls`, for `genmc` a `positive` GenMC case); a loom test whose
  model source cannot be read; a loom `failure` that some model source of
  its tests holds in no message literal of an assertion, a panic or an
  `expect` (the argument after one comma of `assert!` and
  `debug_assert!`, after two of their `_eq` and `_ne` forms, and the first
  of `panic!`, `unreachable!` and `expect`, where the literal is the
  argument's one token; in a group that holds a macro fragment or a
  repetition directly, only a literal that opens the group is a message,
  so an assertion there holds none; each string literal of a group that
  gives no message, directly in it or in the body of a repetition
  there, counts as one more literal that may hold the failure where the
  group holds a fragment, where a fragment or the operator of a
  repetition stands for the macro's name or for the callee
  (`$p!(..)`, `$($p)::* !(..)`, `.$m(..)`, `.$($m)?(..)`), or where an
  `expect` call holds an outer attribute), as the whole literal, its text before the first `{`, or the
  text after one of its `: ` separators, or that more than one message
  literal of one model source holds; or a GenMC `failure` that is not
  the text of exactly one `c"..."` literal that is the last argument of a
  `check!` call in the kernel file of its case's family, as the `killed`
  rule of `run` below reads such a call, or whose family has no kernel
  file;
- `disposition`: a row with no disposition, more than one, or a malformed
  one: a `kill` that is no nonempty list, a `survives` or `unrun` that is
  no object, a `passed` entry holding a `failure`, a missing or blank field such as a `survives` row with an
  empty reason, a lane other than `loom` or `genmc`, `kill` entries
  naming a lane twice, or an empty `passed` or `needs` on a row outside
  `UNMODELED`;
- `enclosing item`: a row without a binding and without a `scope`, or a
  row whose enclosing item resolves to other than one body (a header that
  normalizes to empty text resolves to none), whose site lies outside
  that body, in another item with the same body text included, whose body
  lacks the row's `find`, or whose site lies in an `fn` or `impl` nested in
  that body;
- `revision`: a `kill` or `survives` row whose `revision` is no string of
  exactly 40 lowercase hex digits;
- `row`: a malformed row: no object, a missing `id`, `path`, `op`, `find`
  or `replace`, a blank or repeated `id`, a `path` outside `files`, an `op`
  outside the four, a key outside the row's fields, both a `binding` and a
  `scope`, or an `id`, `path`, `find`, `replace`, `binding` or `scope`
  value of the wrong type.

The compiler ends a line and a line comment at a line feed alone, so
behind a carriage return with no line feed behind it a reading by line
ends and the compiler can read different tokens. `check` refuses a Rust
source that holds one wherever it reads the file's tokens: a scoped file;
a root file, a module file or a path holder whose declarations the scope
rule reads; each file the model source lookup reads, the model source
included; and a source of the kernel package that the token reader
accepts. The refusal names the file, the line of the first such carriage
return counted by line feeds, and the reason `a carriage return with no
line feed behind it`. A source under `crates/kestrike/src` that `check`
reads no token of keeps its result: the search for path holders reads a
file's whole text, comments included, and finds the same attributes under
either line end. In a scoped file, a root file, a module file, a path
holder and a file of the lookup, a carriage return and a line feed are
read as a line feed ahead of every reading of the file's tokens, so such
a file reads as one
whose lines end in a line feed. A source of the kernel package is read by
the tokens as its bytes decode, and its include scan alone reads a
carriage return and a line feed as a line feed. The catalog and the
declarations are read with a carriage return and a line feed, and a lone
carriage return, as a line feed.

The token comparison reads each Rust source of the kernel package as its
bytes decode, line ends and a byte order mark as they stand, once more with
the token reader of the tools library. A macro invocation is a path, `!`
and a group, where the path's last name is raw or no strict or reserved
keyword of edition 2024, the kernel package's edition, nor `_`, and each
earlier name is raw, `crate`,
`self`, `super`, `Self` or no such keyword; or `macro_rules`, `!`, a name
and a group; its line is that of the path's first entry. A site is an
invocation named `check` among no other invocation's tokens, inside no
attribute's brackets and no `macro` item's groups, whose last argument
stands behind a comma, with a nonempty argument before each comma ahead
of it, and is one C string
literal, cooked or raw, with one trailing comma allowed. A message is
credited where one site carries it, no other invocation or `macro` item
stands on its line or spans it from an earlier line to its closing
bracket, and no invocation or `macro` item stands among its tokens. The pattern scan's rules for the first line and
for another name of `check` count on its side, so a kernel that opens
with `#!` and not `#![`, or gives `check` another name, is refused where
the tokens credit its messages. A path attribute is `#`, an optional `!`
and a bracket group opening with `path`, or with `cfg_attr` and an entry
opening with `path` behind its first comma, at any depth, either name raw
or not; it is compared by the line of its `#` counted by line feeds, the byte
offset of its `#` in the source's text, and the
text of its string literal, `no text` where it holds none. A source with
a carriage return that no line feed follows is refused ahead of the
comparison, so the include scan, which reads each `\r\n` as a line feed,
counts the tokens' lines. Where one reading
alone holds an attribute the other lacks, the sentence counts each
reading's attributes of that text on the line; where each holds one the
other lacks, each such `#` draws a sentence with its own two counts. Each sentence of a source opens with the
package's name, the source's path in it and the line. A kernel of another
edition than the package's is read by the keywords of edition 2024. A
check inactive under `cfg` counts on both sides, neither reading sees a direct call of
the function the macro expands to, and neither reads a path attribute
whose name or whole bracket group a macro's metavariable supplies, such
as `#[$name = "x.rs"]` or `#[$m]`; a `path` head whose value is a
metavariable, such as `#[path = $p]`, is read by the tokens with `no
text` and refused. The file name rule
compares the keys of the token comparison alone: a source the build
compiles and the comparison does not key, such as a file under a
`target` component, one behind a link to a directory or one a path
attribute loads, can share a case's file name and pass. A package whose
walk keys no source, such as one whose only files stand under `target`
or carry no `.rs` name, is compared nowhere and draws no case sentence.
A source the token reader refuses, and one it accepts that holds a
carriage return with no line feed behind it, reaches no include scan: the
shared include scanner and the include walk read its text as empty, and
where any source is refused the package's files are listed without the
walk's include step; its refusal stands for it, the token reader's where
both apply. The report lists the
token reader's refusal, the carriage return's refusal or the `check!`
sentences of each source, then
the case sentences, ahead of every other refusal, and its path attribute
sentences right behind those of the shared include scanner.

The rows of a listed file that is not read are not matched; the file's
own refusal names it. `check` prints one JSON report with the refusals,
each row's disposition (null for a row with none or more than one), the
unrun rows, the site count, the excluded files, `stop`, present only
where a construct stops every exclusion, as one line with the
construct's place and name, `record`, present only where `--record`
names one, as the record's path as given, followed for a stale record
by `: stale and not used, since`, the first listed path that makes the
record stale, whatever the cause, and the words `is newer than the
record or cannot be inspected`, and
`credited`, true
exactly when `check` refuses nothing, no row is unrun and the files hold
at least one site. Exit 0 is a catalog without refusals, unrun rows
included; 1 is a refusal; 2 is a catalog, declaration or package that
cannot be read, a package whose path, with links followed, names no
directory, a build record that is refused, a path that leaves the
checkout or a GenMC case name of
another shape than a case name has,
reported as `{"error": ...}` on standard output. A build record is
refused, before any other input is read, where FILE names no regular
file, cannot be read, is larger than the bound, is empty, is no UTF-8 text
without a NUL, holds a `<file>:` line that names no file or another
line that is neither empty, `#` alone, a line that starts with `# ` nor an
output's rule, which holds `: `, over the
files of the `<file>:` lines, holds no rule for
`libkestrike-<hex>.rlib`, or lists
no source under `crates/kestrike/src`: no listed path leads strictly
under the place that directory leads to, and the record is fresh or no
listed path's text starts with `crates/kestrike/src/`. A path leaves the
checkout, and its file is not read, where the declared kernel package is
absolute, holds a `..` component or is a link out of the checkout; where
an entry of that package, `crates/kestrike/src` or a directory above it, a
source under it, a module file or a listed file is a link that leads
outside the checkout, or stands too deep for its links to be inspected;
and where a `#[path]` attribute names a target that is absolute, or
whose path, each link followed before the `..` after it, leaves the
checkout or reaches a directory no repository path names, and declares a
module on the path of a loom test whose model source `check` reads, a
test of a `kill` or an `unrun` entry; each such attribute of a module
declared more than once is held. The classification holds each path
attribute of the form `#[path = "..."] mod name;`, in every `.rs` file
under `crates/kestrike/src` whose tokens it reads and in each module
file it parses, to the checkout the same way. For such an attribute
inside an inline module, the reading of the `.rs` files under
`crates/kestrike/src` holds the target from the file's directory and
from the directory named by the file's stem, each extended by the inline
modules' names; for a file named `mod.rs`, `lib.rs` or `main.rs` both
are the file's directory. The parse of a module file holds the target
from one directory, the one that file's bare declarations load from,
extended by the inline modules' names. A file
that holds a carriage return with no line feed behind it, that the
token reader refuses or that cannot be read is a construct of the stop,
and the classification gives it that and leaves its attributes unheld.
A module gives no model source, with its
attribute unheld, where the attribute stands on an inline module, holds
an escape, or names a target other than an absolute one below an inline
module or a module file that a path attribute moves. Build state under a `target`
component of the kernel package is set aside: it is neither read nor held
to the checkout. The catalog and the three declarations are read where a
link at their paths leads. A case name, under the declaration's `cases`
or in one of its profiles, is a lowercase ASCII letter followed by
lowercase ASCII letters, digits, `_` or `-`: the lane names a directory
and files after it. A usage error exits 2
with the tool's usage text on standard error and no report, and `--help`
prints this text and exits 0.

A passing check shows that each cataloged text is unchanged and that each
site has its rows. The test outcomes live in each row's disposition: the
report maps each row to its disposition and lists the unrun rows. An
entry's `failure` is held to the model source or the kernel file of its
tests, a file that other tests share; the run that sets the disposition
shows which of those tests fails with it. An entry's tests are held to the
positive tests of its lane; that they reach the row's site and ran under
its plant is the claim of the run recorded in the row's `revision`.
Several weakenings keep every row's text and pass: two consumers of one op
that exchange their strength constants, or a consumer edit that leaves its
constant another `S::NAME` mention of the same op; an edit to the consumer
outside the scoped files of a constant `EXTERNAL` pins; any caller
choosing another strength; an ordering taken from a constant defined
outside the scoped files; a word forwarder that ignores the ordering it is
passed; a forwarder invocation on another type beside a hand-written impl
for the production word; a path `std::sync::atomic::fence` that a local
`mod std` resolves elsewhere; and a cataloged statement kept in its item
while a dead branch, a
non-test `cfg`, the text of a test-only element after its first `{...}`
block, or an unreached path holds it and a weaker access does the live
work. Such text follows any first block that does not end its element:
for example the `else` of a test-only `if`, the rest of a `const` or `let`
initializer, the later arguments of a call that holds a closure body or a
struct literal, a method call on a block, a body after a struct pattern,
or an item body after a braced const argument in its header. The
predicates read as test-only are `cfg(test)` and `cfg(all(test, ...))`;
any other `cfg` is read as production text, on a module declaration as on
a site, and an inner `#![cfg(test)]` of a module file is read as
production text too. The scope rule reads `mod.rs`, `lib.rs` and
`main.rs` of the crate's source directory as the crate root; how those
files include one another is outside it. A constant left with no in-file
mention and no `EXTERNAL` pin is refused. A constant with no in-file
mention whose `EXTERNAL` pins of its file do not agree is unread as well
and is refused.

`run` is an operator command. It needs the workflow's `STABLE` toolchain
and, for its Cargo configuration read, the `NIGHTLY` toolchain. It refuses
a start with SIGCHLD ignored, whose children's exits it could not read, then
a start with `GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`,
`GIT_COMMON_DIR` or `GIT_OBJECT_DIRECTORY` set, which would point its
Git commands at another repository or index, then
a `DIR` inside the checkout, a `DIR` that cannot be listed (a regular file
among them), is not empty or cannot hold the copy, and a checkout where
`git status` names a path under `crates/kestrike-tools`, changed or
untracked and not ignored, or a change of the root `Cargo.toml`,
`.cargo/config.toml`, `scripts/tool.sh`,
`.github/workflows/agent-checks.yml` (whose `STABLE` pin the launcher
builds the tool with) or the root `Cargo.lock` (from which the
launcher's locked build resolves the tool's dependencies), and a
checkout whose index marks an entry at one of these paths
assume-unchanged or skip-worktree, which hides a change of it from
`git status`, so the
report's revision names the code that judged
it: the launcher builds the tool, which holds the run's judgments, from the
working tree on each call, and a lane the run starts runs in the copy. The
check is what `git status` and the index flags report for these paths.
Both Git calls pass `-c core.fsmonitor=false`, which turns a file-system
monitor off in Git 2.36.0 and later, and the status passes
`--ignore-submodules=none`, so a submodule under one of these paths
that is checked out at another commit is a change whatever
`submodule.NAME.ignore` says. In a clone made under `core.ignoreStat` true, or in a
sparse checkout that leaves one of these paths out, a clean checkout is
refused, since its entries carry such a mark.
It compares no bytes: a file that a filter or an end-of-line conversion
changes while Git reports it clean starts a run. Nor does it hold a source
restored under an older file time, which Cargo's fingerprint does not see. It copies the checkout's `HEAD` to
`DIR/copy` with `git archive`, prints that revision on standard error,
since uncommitted changes stay out of the copy, and refuses a copy that
is not that revision's tree at the checkout's top: it compares each file
and link that the tree lists recursively with the copy, by mode and by
blob id, a file's bytes and a link's text, and names the first path that
differs, as a path does that an
`export-ignore` attribute left out or whose bytes an `export-subst` or an
end-of-line attribute changed. A submodule's path must be the empty
directory the archive writes there; a submodule's commit and contents are
in neither the copy nor the comparison. A tree record with no entry below
it is not compared, so an empty directory that the copy lacks goes
unseen. Each Git call of the run reads the
repository's own objects, with replace entries off.
It refuses a copy whose
catalog `check` refuses, with the crate sources walked in the copy, and
prints the report's refusals, or its error, followed by `; stop: ` and
the report's `stop` line where the report holds one. It refuses a copy
whose workflow names no `STABLE`, `NIGHTLY` or `LOOM` pin, bare or in
matched quotes, and a copy whose workflow states a value of its `env`
block bare where YAML reads the bare value as a number, a boolean or a
null: the hosted workflow reads such a value by its type, so the value
stands in quotes. From that check on, the catalog, the GenMC declaration
the run keeps, each scoped file's text and digest and the model source of
each loom test of a `kill` or an `unrun` entry are those `check` read in
the copy, each from the one read of its path: a file that changes in the
copy behind the check changes none of them. The run still reads the copy
by name where it compares each scoped file with that digest, lists the
kernel package, looks up the model of a loom test `check` held to none,
and judges a GenMC case, whose judge reads the declaration's package, the
kernel file and the declared files in the copy. It refuses scoped files
whose bytes differ from the bytes `check` read, and a planted file whose
bytes a text restore cannot reproduce, such as CR LF line endings. It
reads the merged Cargo
configuration with `cargo +NIGHTLY config get` in the copy, and in the
kernel package when a GenMC case is selected, and refuses an entry the
GenMC judge's `check_config` refuses, a `LOOM_*` environment entry when a
loom test is selected, or a read that fails, with Cargo's exit code or
signal. Each read has 60 seconds and 1 MiB of Cargo's standard output, and
records under `DIR/evidence` the configuration's projection: the entries
those rules read, each with `null` in the place of its value. Cargo's
standard error goes to the null device. The configuration and that stream
can hold a registry token or a URL with credentials, so the run writes
neither to a file or to its own streams.
When a GenMC case is selected it refuses a copy whose declaration the
copy's GenMC judge refuses on the unweakened sources:
`check_transcription`, a binding whose kernel or production operation
drifted or a declared file that is absolute, holds a `..` component, is
a link out of the copy or holds a carriage return with no line feed
behind it, or `check_correspondence`, a case that disagrees
with the litmus tests it names. A plant then differs from the judged
sources in its one site. It refuses, before a path is built from the name
or a lane starts, a GenMC case whose name is no case name, and a loom test
whose name holds a `/` or a NUL byte, since each names files under `DIR`.
A run with a loom test refuses a copy that resolves a loom version other
than the `LOOM` pin or whose resolution fails. It writes its copy, build
outputs, evidence, `progress.json` and `report.json` under `DIR`; the
toolchains, the GenMC checker the lane builds under
`~/.cache/kestrike-genmc` and Cargo's registry caches are its only writes
elsewhere. Each output is a new file whose name carries a serial number
and, for a planted run, the row's catalog position, never its id. The
selected rows are every row, or each `--row`. A row's entries are its
`kill` entries, its `survives` passed entries or its `unrun` needs; a row
with none is `skipped`, with the row's reason, which agrees with a
`survives` row that no model runs.

First the baseline: each test the selected rows name runs once on the
unweakened copy, and each must give `survived`, or the run stops with exit
3 and no row result, and must leave every scoped file a regular file with
the unweakened copy's digest, or the run stops with exit 4. Then, per row,
`run` writes the plant, the row's
`replace` at its one `find` in the production text, as a new file created
exclusively beside the scoped file, with its mode and a later modification
time, runs each test the row's entries name once and judges that run for
each entry, then checks that the planted file still holds the plant,
writes the unweakened file back the same way, and stops with exit 4 when
the plant had changed, the unweakened file cannot be written back, or any
scoped file is then a symbolic link, no regular file, unreadable or one
whose digest differs from the unweakened copy's. A plant a test removed,
replaced or made unreadable is written back with the unweakened file's
mode. The restore also runs when a
test's run fails or the run is interrupted by SIGINT, SIGTERM or SIGHUP (each
one the invoking shell did not ignore), and it runs with those signals
blocked. From before a row's plant is written until its restore has been
checked, and while a baseline test runs, a handled signal is recorded: it
ends the running test's wait and starts no further test of the row, and
the run ends once that test's process group has ended, through the
restore. Each test runs in its own session; when it
ends, times out or is interrupted, its process group gets SIGTERM, then
SIGKILL once the leader has exited, a further signal arrives or 45 seconds
pass, which outlasts the lane's own 30-second grace.

- A loom test runs as `cargo +STABLE test -p kestrike --lib --release
  TEST -- --exact` in the copy, with the workflow's toolchain pins; every
  `LOOM_*` variable and every compiler, wrapper, flag, target, runner,
  profile and output-directory variable (`RUSTC`, `RUSTC_WRAPPER`,
  `RUSTC_WORKSPACE_WRAPPER`, `RUSTFLAGS`,
  `RUSTDOCFLAGS`, `CARGO_ENCODED_*FLAGS`, `CARGO_BUILD_*` but
  `CARGO_BUILD_JOBS`, `CARGO_TARGET_*`, `CARGO_PROFILE_*`) cleared and
  every other inherited variable, `RUSTC_BOOTSTRAP` among them, passed on
  unless the lane sets it;
  `RUSTFLAGS="--cfg loom"`, `CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`, the
  count the loom lane builds the library test target at
  (`LIBRARY_TEST_UNITS` of `scripts/rust-lane.sh`), `CARGO_TARGET_DIR` and
  `CARGO_BUILD_BUILD_DIR` under `DIR`, plain Cargo status lines and a
  60-minute deadline.
  `killed`: the test failed and a panic in its output reports the location
  of the one assertion, panic or `expect` whose message literal holds the
  entry's `failure`, the line of its macro or method name in the test's
  model source, with the failure in its first message line. `survived`:
  `test result: ok. 1 passed; 0 failed; 0 ignored`, so a filter that
  matches no test, or an ignored test, gives `no verdict`. A planted row's
  results count once `cargo` reports compiling `kestrike` under the
  plant; the row's later tests reuse that build. A loom result records no
  search bound: with every `LOOM_*` variable cleared and refused, the bound
  is the one the test's model source sets at `revision`.
- A GenMC entry runs `bash scripts/rust-lane.sh genmc PROFILE CASE...` in
  the copy, with each case once, `EVIDENCE` under `DIR` and plain Cargo
  status lines, under 20 minutes per case plus 45, the sum of the lane's
  own deadlines and 5 minutes; the profile is `pr` when it holds every
  case, else `scheduled`. `run` judges each case's raw output with the
  tool's GenMC judge over the copy: its configuration and command checks
  first, with the identity record's fields checked for shape, then
  `judge_case`. `survived`: `judge_case` accepts the case's positive
  declaration. `killed`: it accepts that declaration as a violation that
  names the case family's kernel file and the entry's `failure` as its one
  `check!`: the violation stands at the line of the one `check!`
  invocation outside comments and literals that carries the failure as its
  last argument, counted by line feeds. `check` refuses a kernel on which
  the token comparison above reads this rule otherwise, so such a copy
  stops the run with exit 2 before any row. The call is read by its text:
  `check`, `!` and `(`, `[` or `{`, with white space and comments between
  them, and the failure as a `c"..."` literal with only white space,
  comments and one comma between it and the bracket that closes the call
  as it opened. A raw C string is no message. The line is that of the
  `check` token, also where a path before it starts on a line above. The
  message is refused where its line holds another `check`, `!` and
  opening bracket, where the kernel file starts with `#!` and not with
  `#![`, and where the kernel file gives `check` another name with
  `as`. The reading does not show that a call is expanded or
  active under `cfg`: a `check!` among another macro's tokens and a
  literal that ends a condition count as candidates, and a line at which
  no check fires gives `no verdict`. The judgment compares the kernel
  file's name and that line with the violation's, not the assertion's
  identity. A planted case counts once the
  lane's `cargo check` of the case compiled the kernel package.
- Anything else is `no verdict`, with its reason: a timeout, missing
  rebuild evidence, another failure text or assertion, an ignored or
  absent test, a build failure, a crashed test, or a lane output the
  judge refuses.

`progress.json` holds the report so far, rewritten whole before the
baseline, after each baseline test, after each loom test and GenMC batch
of a planted row and after each row, with `active`, the row or `baseline` in progress, or null
between them; a planted row in progress holds no `agrees`. It is the
record of a run that stops after its configuration checks. `report.json`
holds `revision`, the copy's; `pins`, the toolchain pins with the `rustc`
version, the host architecture, the CPU count, `CARGO_BUILD_JOBS`, the
codegen units of the loom tests' release build (`release codegen units`), the
loom version the copy resolved (`loom resolved`) and the digest of the
copy's root `Cargo.lock` as the `cargo tree` of that resolution leaves it: the one the
revision tracks where it satisfies the manifests, else the one the resolution wrote (`Cargo.lock
sha256`, null where that path names no regular file it can read, a link included; the GenMC cases build
against the kernel package's own lock); `baseline` and, per row
under `rows`, the plant, `expected`, `results`, `seconds` and `agrees`, or
for a skipped row `result` and `reason`; `mismatched`; `no verdict`, the
rows with a test that no entry judged `killed` or `survived`; and the
run's `seconds`, from the command's start to its last row. Each result
holds the command (for a loom test with its `RUSTFLAGS` and unit count), `exit` (a GenMC
case's own, an integer or null, with the lane's as `lane_exit`), its
`seconds` (for a GenMC case, the whole lane run's), the output's path and
sha256 digest, shared by the results of one run, and the result with its
reason, and for a GenMC case the `executions` its accepted judgment
counted. A `kill` row agrees when every result is `killed`, a `survives`
row when every result is `survived`; an `unrun` row always agrees. Both
JSON files get the mode a plain create gets under the umask.

Exit 0: a completed run whose every row agrees; 1: a completed run with a
row that does not, named under `mismatched`, or an unhandled error, shown
by one line `weaken-orderings: MESSAGE` and no `report.json`; 2: a refused work directory,
checkout, copy, catalog, configuration, GenMC declaration, case or test
name, pin or file, a
`--row` that names no row, or a usage error; 3: a red baseline; 4: a
baseline test that left a scoped file changed, a changed plant, a failed
restore or a restore that left a scoped file changed. A completed run writes `report.json` and
prints its path, `mismatched` and `no verdict` as one JSON line. Exits 2,
3 and 4 print `weaken-orderings:` and the reason on standard error, for
exit 3 the baseline results as indented JSON. A handled signal before the
report is written restores the plant and prints
`weaken-orderings: signal NUMBER`, with no `report.json`; the tool then
ends itself by SIGINT, whichever signal arrived. Obligation credit comes from lane
receipts alone, and `run`'s outputs are the files under `DIR`.
