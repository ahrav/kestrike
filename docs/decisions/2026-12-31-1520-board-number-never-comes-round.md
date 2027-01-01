# 2026-12-31. A release board's attachment number never comes round

`Releases::attach` of `crates/kestrike/src/net/fetch.rs` raises the
board's attachment number by a checked addition. A board whose number
stands at `u64::MAX` attaches no further namespace: the attachment
panics, in every profile. Until now the addition was plain. A build
with overflow checks, as the dev and test profiles are, already
panicked there; the release profile, which sets no overflow checks,
wrapped the number to 0.

The check holds one invariant, for the methods that make the pairing
check: such a method of a core reads and indexes the requests of the
namespace it was built for, and of no other. A
fetch core and an upload core keep the number they were built at, and
their pairing checks pass where the board's address and that number
both agree. A fragment lease keeps the number too, and
`Releases::release` credits a request only for a lease of the board's
present number. A core or a lease can outlive its namespace. A number
that came round to the one such a core holds would let its pairing
check pass for a later namespace on the board, and each method behind
the check would index that namespace's requests by the kept core's
slots.

Three methods that take a namespace make no pairing check:
`UploadCore::holds_share` and `UploadCore::first` of
`crates/kestrike/src/net/upload.rs`, and `FetchCore::destined` of
`crates/kestrike/src/net/fetch.rs`. Their caller supplies the matched
pair: outside tests each is called by the engine's client alone, with
the namespace the client built its cores from. A change
under review gives `FetchCore::destined` a check of the namespace. The
checked number says nothing of a method that makes no check.

Reason: the two forms were a check in the code, or the bound stated in
words where the number is raised, as the bound of `rx_drawn` is stated
in `crates/kestrike/src/net/datagram.rs`. The choice goes by what the
path costs and what the check protects. An attachment runs once for
each namespace built, so the check lands on no path of a frame, a
completion or a tick, and it needs no measure. What it protects is the
pairing check, which each method that makes it relies on. The bound of
`rx_drawn` protects a count's meaning, and a check of it would stand
on the receive path: the native transport raises that count once for
each receive call, and another transport may raise it for each
datagram. So the number is checked and that count is not.

A refusal through a new variant of `FetchCoreError` was weighed and
not taken. It would add an item to the engine client's public errors,
an arm to the hosted wording and a row to the typed-outcome register,
for a state no run reaches: 2^64 attachments on one board, which at one
attachment a nanosecond take over five hundred years. A panic is the
form the pairing checks themselves take, and it gives the release
profile the stop the dev profile already had.

No path of the product reaches the bound, and no number or counter
that a hosted caller reads changes.

The panic unwinds out of `ClientNamespace::new` of
`crates/kestrike/src/net/client_namespace.rs`, which charges its
caller's budget ahead of the attachment, and the engine's budget has
no refund. The constructor therefore stages the charge and publishes
it once the namespace is built, as the client's own builder stages its
charges: a caller's budget is charged for a namespace that was built,
and for nothing else. A caller that builds a namespace directly and
catches the panic keeps its bytes for a later build. The attachment
stays behind the board's check and the charge, so each refusal leaves
the board unattached and its number as it stood. The case
`a_refused_build_leaves_the_caller_s_budget_and_the_board_as_they_stood`
of `crates/kestrike/src/net/client_namespace_tests.rs` holds both: a
budget one byte short is refused with the board's number and the
budget unchanged, a board at its last number unwinds out of the
constructor with a budget that was partly spent beforehand unchanged,
and that budget then builds on the board that refused the short one.
It rejects a charge written to the caller's budget ahead of the
attachment, and an attachment made ahead of the charge.

The case `a_board_at_its_last_number_attaches_no_further_namespace` of
`crates/kestrike/src/net/fetch_tests.rs` attaches a namespace under
`u64::MAX`, runs a method of its core, and requires the next
attachment to stop with the check's words and to leave the board's
number as it stood and the board free. Under the last number it also
drains the rights of the attachment before: a lease that outlives
that attachment stays reserved as an orphan, its drop discharges the
orphan and credits nothing to the request that took its table slot
and its handle, and a lease of the last attachment is released to its
own request. It rejects a wrapping
addition, under which the next attachment succeeds, and the plain
addition, which stops with the overflow check's words in a test build
and wraps in a release build. It also rejects a board that ignores a
lease's drop under its last number, and an attachment that marks the
board in use ahead of the checked addition. The test-only
`Releases::start_board_at` sets the number, beside `start_wire_at`.

The terminal identity catalog of
`crates/kestrike/src/net/terminal_tests.rs` held a family for the
board's wire generation and none for its attachment number. It now
holds one, the release board's attachment number at `u64::MAX`, with
this case as its probe at the actual width. The obligation record
`terminal-identities-issue-last-and-never-repeat` of
`verification/obligations.json` cites the case, and
`scripts/test-inventory.json` lists it for the `net_unit` target, so
the ordinary selection requires it. Before, the record was credited
with or without the case: a tree that dropped it passed the catalog's
check. The record's invariant speaks of each counter and keeps its
words.

The row of `verification/models/links.json` that anchors
`Releases::attach` for the action `CAttach` of `tla/Identity.tla`
records the item's new digest. The pairing stands: the function still
numbers the next namespace and marks the board in use. The model's
action is enabled only below its last core, so the code now stops
where the model takes no step.

This replaces no decision.
