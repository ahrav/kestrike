# 2026-12-31. The module walk refuses a cooked `path` value with a backslash

The module walk of the receipts' verifier (`path_values` and `walk` of
`crates/kestrike-tools/src/verify_receipts/module_walk.rs`) ends with a
fault of the class `Unreadable` at a `mod` item whose `#[path]` value is a
cooked string that holds a backslash, inside `cfg_attr` too, on an item that
ends in `;` and on an inline block. The fault names the file, the item and
the value as written, and says that the walk decodes no escape. A cooked
value with no backslash and a raw value are read as before, with one
reading put right: an attribute whose name is written `r#path` is a `path`
attribute, so its value is the item's one file, where the walk took the
default file for a second way beside it.

A `path` value is that of a `path` attribute: `#[path = "..."]` itself, or an
attribute that a `cfg_attr` applies behind its predicate, in a nested
`cfg_attr` too. The walk takes them from `installed_paths` of
`crates/kestrike-tools/src/orderings/sources.rs`, which reads the attribute's
tokens; an attribute that can supply no `path` is not read, so its text is
held to no lexical rule of that reader. A configuration key named `path`
in a predicate, and a `path` among the data of another attribute, redirect
no module, so they give neither a fault nor a file, where the walk took
each such text for a value.

A `path` attribute whose value is no plain string literal, as one with a
suffix, ends the walk at its item with a fault of the same class that names
the file and the item, also where the value holds a backslash. The compiler
builds no file by it, and a walk that passed over it would claim the tests
of the default file. Where a `cfg_attr` holds it behind a condition that a
build does not meet, that build takes the default file, so there the refusal
is the walk's own and stricter than the compiler.

This adds to the entry of 2026-12-06 in [Decisions](../DECISIONS.md) that
opens "The module walk of `scripts/verify-receipts.py` yields one result for
each way", which states the places of a `mod` item. It turns two sentences
of the entry of 2026-12-30 there that opens "The catalog's admission takes a
control's expected panic text from the function that the compiler builds".
One is "The regression search takes a file from no cooked `path` with an
escape": the search still takes none, and now it says why. The other is
limit (f), as far as it speaks of "a module's default file where a
`cfg_attr` holds a `path` with an escape": the search refuses that test.

Reason: the compiler decodes the escape, so the value names another file
than the one written. The walk dropped such a value and said nothing. A
plain one left its item with no file, so the row's sentence said that no
test is declared. One inside `cfg_attr` left the default file, which the
build that meets the condition does not compile.

No escape is decoded. A decoder would have to follow the compiler's escapes
exactly, for a literal that no source of the tree holds; the refusal is
true of every escape. The fault arises when the walk reaches the item, so
the first way still ends a walk ahead of a later item.

What each reader does with it is what it does with a file that cannot be
read. The regression search refuses the row with "cannot be resolved" and
the fault's reason, the reader of the history names ends the admission as a
crash, and the plant selection ends its search with no file.

Limit: the name of an `include!` file with an escape is still passed over
with no word (`included` in the same file). That call is read while a
name's declarations are gathered, ahead of every step.
