# 2027-01-02. A start inside a macro's call or a macro's own text keeps the line that the count alone draws

The entry of [Decisions](../DECISIONS.md) of 2026-12-22 that opens "A generic
list behind `new` is read by two readings" promises that no source which the
no-Python rule refused by the reading of the count of `<` and `>` alone passes.
Point (6) of the entry of 2026-12-26 that opens "The no-Python rule's reader of
a Rust source reads six forms otherwise than before" let one kind of source
pass: a call behind brackets that open behind no `::` with `&`, `*const`,
`*mut`, `dyn`, `impl` or `fn` and hold no path to `Command`, where both
readings end the list behind `new` at one `>` and the list holds a `<` that
the two close apart.

**The decision.** That reading stands outside a macro. Inside the group of a
macro's call, and inside a macro's own text, the reader draws the line as it
did ahead of the entry of 2026-12-26:
`strip!(<&std::process::Command>::new::<{ 1 < 2 }, fn() -> u8>("python3"));`
is refused. The reader expands no macro.

Reason: a macro that drops the `&` makes a start of those pieces, which the
source spells in their order, and the older promise names no exception for a
macro. Outside a macro's text the pieces are what the compiler reads: a
reference, a pointer, a trait object and a function pointer name another type,
whose `new` starts nothing, so those lines stay undrawn.

What `launches` of `crates/kestrike-tools/src/tools/no_python/rule.rs` takes
for a macro:

- **A call.** A round, square or curly bracket directly behind a `!` that
  stands directly behind a word opens the group of a macro's call, and the
  group runs to the bracket that closes it, or to the source's end where none
  does. The word names no macro where the source spells it plain as `break`,
  `if`, `in`, `match`, `mut`, `return` or `while`, or where it stands behind
  the quote of a label: each of the seven is a keyword of every edition, and an
  operand may stand behind each, so the `!` of `if !(..)` negates a group.
- **A macro's own text.** The bracket behind `macro_rules!` and a name.

The starts of a source are read in the source's order, so the reader keeps
one index for this, the index behind the furthest such group that opens ahead
of the start, and asks the matching of the brackets that it holds already
where a group ends. It makes no list for it.

Limits:

- An attribute is no call. A start in a function below an attribute stays
  undrawn, as it was: below `#[strip]`,
  `<&std::process::Command>::new::<{ 1 < 2 }, fn() -> u8>("python3");` draws
  no line, though a procedural macro may stand behind the attribute.
- A `macro` item, the declarative form that no stable compiler takes, is no
  macro's text for this reading, and a start in one stays undrawn.
- A word ahead of the `!` that is a keyword from a later edition on, as `try`,
  counts as a macro's name, and so does a keyword of every edition outside the
  seven, as in `yield !(..)`: the line is drawn there as in a call.
- A call of a macro whose text names no interpreter passes, whatever brackets
  it holds.
- The sentences of `docs/agents/tools.md` on a macro that makes a start of
  pieces which the source does not spell together stand: the reader draws no
  line for those.

On the tree this was made on, the rule's verdict is the same with the change
as without it: no source of the tree holds such a start, in a macro or outside
one.

Cases: `a_list_ended_by_a_miscount_draws_no_line_behind_a_receiver_that_is_no_path`
of `crates/kestrike-tools/tests/no_python/rule.rs`, whose row on `strip!` now
draws its line, beside a call that names no start and the rows on a macro's
text, on a group that is no call and on a start behind a call that closed.
