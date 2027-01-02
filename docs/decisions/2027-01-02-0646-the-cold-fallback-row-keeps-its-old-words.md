# 2027-01-02. The row of the cold fallback keeps its old words, with a mark that they are not kept today

The row "The cold fallback" of
[the durability guarantees](../durability-guarantees.md) says what a cold
open behind a committed fallback clear gives up: what the refused
checkpoint held. Those words stand as the promise.

This withdraws, as a bound, the first sentence of the entry of 2026-12-22
in [the decision record](../DECISIONS.md) that opens "A cold open behind a
committed fallback clear gives up what the refused checkpoint held and the
entries that only the suffixes of its replay ancestry would recover." The
sentence stays as a mark of what the code does not keep today, and the
entry keeps every word. The rest of that entry stands.

The mark stands directly behind the row's old words, and the sentence that
the entry added follows further on as an account of what the code does
today. The row ONE-SLOT-COUNT of
[the storage assumptions](../storage-assumptions.md) and step 4 of
[the handoff runbook](../runbooks/failover/RB-handoff.md) stated the same
loss, and each now gives the promise, the mark and that account.

**What shows it.** The case
`host::duties_capture_fallback_tests::a_cold_open_behind_the_clear_misses_an_entry_of_the_checkpoint_and_one_that_its_suffixes_alone_held`,
over simulated media. A tenure loads a checkpoint and takes one fill,
whose entry lands in its suffix, and it publishes no checkpoint. A warm
restart serves an entry of the checkpoint and that fill. A load over a
damaged unit of the checkpoint is then refused, and its clear commits. The
damage is taken back, and the restart over the cleared record misses both.

**What would keep the promise:** a store record that names suffixes and no
checkpoint, with a start that replays them. That code is stated as an
issue and is built behind a design on paper. This decision changes no code
and no case.

Reason: the row is what a user of the cache can rely on. Where the code
falls short of it, the code has to change, and until then the row says so.
A sentence that adds the shortfall to what may be lost makes the promise
smaller instead.
