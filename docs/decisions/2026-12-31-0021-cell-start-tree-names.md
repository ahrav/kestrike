# 2026-12-31. Say where the cell's harness names an item the start commit lacks

This changes the entry of 2026-12-03 in [Decisions](../DECISIONS.md)
that opens "A device kind's baseline is built at the start commit". Its
first sentence ends by calling `cell/binding.rs` "the one harness file
that names an item the start commit lacks". These two sentences stand in
the place of that one:

> A device kind's baseline is built at the start commit by the same
> executor that measures each candidate, as
> `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/start-commit-recipe.md`
> gives it: the start commit's tree with the harness alone, where
> `cell/binding_start.rs` stands in for `cell/binding.rs`. The harness
> names an item the start commit lacks only where the start form does
> not compile the name or the recipe gives it: in `cell/binding.rs`
> itself and the files under `cell/binding/`, which the start tree
> leaves as text; inside a call of one of that file's macros,
> `head_form!` and `refusal_cases!` among them, which the start form
> expands to nothing; inside the body of a `macro_rules!` that no line
> of the start form expands; and by a name that one of the recipe's
> patches gives the start tree.

The entry's last sentence and its reason stand as they are. Reason: other
files of the harness name such items in those places, so the old
sentence was untrue of the tree, and these are the places that the start
tree's build admits.
