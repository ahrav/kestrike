# 2027-01-02. An older sentence of a record that no code keeps stands in an open escape row, and the record's `invariant` holds what the build keeps

Six older sentences of five records of `verification/obligations.json`
stand word for word in six open rows of the kind `escape` under
`verification/intake/`. Each row has the place `obligation` and its
record's id as the pointer. The `invariant` of each of the five records
is the text that the base branch holds, byte for byte.

| Record | Row | The older sentence |
| --- | --- | --- |
| `a-incarnation-ends-through-one-exit` | `escape-a-stop-runs-behind-a-refused-connect-on-a-path-that-took-no-custody` | "the caller's stop takes the custody exactly once on each path that took one or that parks, ahead of the end of a lane the caller's lane closure handed back and ahead of a park, and on no path that took none and does not park" |
| `a-incarnation-ends-through-one-exit` | `escape-an-end-behind-a-refused-connect-hands-its-transport-to-the-stop` | "on an end that took no custody and does not park, the end of an unnamed role's wait among them, the transport returns in the result with no stop" |
| `a-owner-configuration-refuses-before-any-write` | `escape-a-key-file-of-longer-lines-holds-fewer-keys-than-the-ceiling` | "a configuration names at most 862 clients, the keys one key file of 64 KiB holds whatever their principals: 862 clients load from a text inside the file bound" |
| `a-parked-get-waits-for-its-fill-while-its-owner-answers` | `escape-a-get-at-a-full-share-waits-and-is-refused-later-or-not-at-all` | "so a peer whose parked GETs and draining requests fill its share has its next GET refused RequestPressure by the owner within ten turns, inside its deadline and counted at the peer's share", inside the sentence that the row holds whole |
| `a-standby-arm-takes-over-in-the-fleet-world` | `escape-a-takeover-s-failed-connect-runs-the-stop-once` | "a takeover whose connect returns, behind its write, an attach error that Driver::of_attach maps to none, as the error of a failed connect is, ends Rerun::Takeover with that error as the refused open's cause, nothing to stop and the transport returned" |
| `installs-that-differ-in-their-prefix-alone-have-one-header-digest` | `escape-headers-that-differ-and-give-one-stream-keep-one-digest` | "an install whose headers differ in a byte outside the quoted lead of a path at its prefix is refused" |

Each row holds, beside its sentence: every state in which the code
fails the sentence, each with the case that shows it or with the words
that no case shows it; the file and the function; `fix.state`
`not-delivered`; and in its `note` when the record held the sentence,
the later words that stand in the `invariant`, and which of the two is
the wider promise. No row names a `cause`: no sweep of a build and no
reading of a simulation's reach was made for one, so
`bash scripts/tool.sh verify-receipts admit` lists each of the six as
open, lacking its cause, its evidence and a catch or an exclusion. Each
of the five records names its rows by their ids in one sentence of its
`reference`.

The rule: an `invariant` holds only what the build keeps, and an older
promise that nobody keeps stays word for word where it is read as open.

Why not in the `invariant`. A green lane credits a record by the tests
the record names, and that credit says nothing of one sentence inside
the `invariant`. A record whose `invariant` held an older sentence with
NOT KEPT behind it was credited as a whole, and the credit then stood
over a sentence that the record's own text called unkept. A row of the
register earns no credit: it names no lane and no test that counts for
its sentence, and the admission prints it as open until a change makes
the sentence true and sets the row's `fix`.

What this takes back. Earlier commits of the same change had put each
of these sentences into its record's `invariant`, with NOT KEPT, the
state and the case behind it, and had given each of the five records a
`contract-change` row. The five `invariant` texts are the base branch's
again and the five `contract-change` rows are gone, since the change
now changes no `invariant`. What those rows stated of each record's
history stands in the escape rows' notes. Three statements that they
made of all five stand here:

- No behavior changed with those commits, and none changes with this
  entry: no line of code differs.
- No text of the five, as those commits had changed it, allowed a state
  that the text ahead of it forbade. The older rule of
  `a-incarnation-ends-through-one-exit` forbids a stop on more paths
  than the later words; the older rule of
  `a-owner-configuration-refuses-before-any-write` is the wider one;
  the older bound of
  `a-parked-get-waits-for-its-fill-while-its-owner-answers` is the
  tighter one; the text of `a-standby-arm-takes-over-in-the-fleet-world`
  ordered the same stop on the same paths; and the clause of the fifth
  forbade what it forbade.
- The cases that the rows name pass as they stand, and each row says
  which of them its record lists.

The fifth record differs from the four. The `invariant` of
`installs-that-differ-in-their-prefix-alone-have-one-header-digest`
did not lose its clause in an earlier change: the base branch's text
holds the clause, with no mark, and the entry of 2026-12-28 in
[Decisions](../DECISIONS.md) that opens "`crates/spdk-sys/native/header-digest.sh`
starts its compiler as the shim's compile starts" took the sentence
back in part. The row is what says, for that record, in which state the
clause fails.

One record keeps a case that an earlier commit of this change added to
its `tests`: `a-incarnation-ends-through-one-exit` lists
`host::incarnation::tests::standby::a_takeover_that_ends_behind_its_write_hands_the_stop_what_its_fencer_released`.
The case holds two sentences that stand in that `invariant`, for a
takeover's end, which no other case of the list drives: that the
caller's stop takes the custody exactly once on a path whose connect
ran and returned an attach error, and that such an end hands the stop
its transport once on an exit that does not park.

What stays as it was. Where a source or a document holds one of the six
sentences, it keeps the sentence with NOT KEPT, the state and the case
beside it: the docs of `CLIENTS_MAX` in
`crates/kestrike/src/host/config.rs` and of `incarnate`, of `Stopped`
and of the module in `crates/kestrike/src/host/incarnation.rs`, and the
entries of 2026-12-15 in [Decisions](../DECISIONS.md) on the owner's
configuration and on the header digest. None of them points a reader
to a record's `invariant` for its sentence.

No code changes with this entry. Whether the code comes back to one of
the six sentences is decided in a change of its own. That change sets
its row's `fix` to `merged` with its regression, as the rules under
[Intake](../agents/ci.md#intake) state, and where it
puts a sentence into an `invariant` it brings the `contract-change` row
for it.

This replaces no decision.
