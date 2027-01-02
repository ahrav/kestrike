# 2027-01-01. The step `get` of `kestrike-client` and of the C program holds the fill set to an exact read behind a later `fill`

A served start keeps the seed of the last `fill` that passed whole, until it
sees an owner change behind that `fill` (`Service` of
`crates/kestrike/src/native/hosted/words.rs`, and `refilled` of
`crates/kestrike-c/native/c_client.c`). A `fill` that fails later leaves that
seed as it is. Behind an owner change `get` passes a `Missing` of the fill set
only where no seed is kept or the kept one is not its own. Both programs keep
this one rule. An object that a `put` published keeps its rule. For the C
program this replaces the words "the fill set among them" under (3) of the
entry of 2026-12-30 that opens "The C program's step `put` puts again as the
hosted program's word does".

Reason: `get` passed every miss of the fill set from the first owner change
on. An object that a `fill` wrote again at the new owner and that was then
lost read `Missing`, and the step still answered `ok`.

Limits:

- A start sees an owner change by a `put` alone. A `fill` that ran behind the
  move and ahead of the `put` that shows the change counts as ahead of the
  change, so the `get` behind that `put` passes a miss of the fill set. That
  `put` need not be the first one behind the move: a fresh start's first
  `put` has no earlier one to compare with and shows no change.
- An exact read that fails on `Missing` shows that an object is not there, and
  not why: on a sound cache an object that expired, that a purge removed or
  that was evicted reads the same.
- `check requests` keeps its rule and passes a miss of the fill set under
  each event arm. It reads a status, which does not say whether the `fill`
  ran behind the change, and no pair joins the status for it.

## Superseded

- `crates/kestrike/src/bin/kestrike-client.rs`, the program's text, in the item
  on `get`, one whole sentence: "Each object put from the change on must read
  exact at each place of the walk it stands at, a place of before the change
  among them, and every other ending, and other bytes, fail the step." It still
  stands, and the sentence ahead of it now says which fill set is held to an
  exact read.

It can be read of each object that a `fill` writes behind the change, and it is
false of one. Behind an owner change a `fill` of one seed passes and then a
`fill` of another, and an object of the first is lost. The start keeps the seed
of the last whole `fill` alone, so the `get` of the first seed reads that object
`Missing` and passes. An object that a failed `fill` published is kept by no
seed either. Two cases show it:

- `native::hosted::words::tests::a_fill_behind_a_move_is_no_proof_for_the_fill_set_of_another_seed`
- `native::hosted::words::tests::a_fill_between_a_move_and_the_put_that_shows_it_and_a_failed_fill_leave_the_fill_set_free_to_miss`

What a reader loses against the former sentence: an `ok` of `get` shows that the
fill set of its own seed reads exact where that seed's `fill` was the last whole
one behind the change, and nothing of the objects of any other `fill`.
