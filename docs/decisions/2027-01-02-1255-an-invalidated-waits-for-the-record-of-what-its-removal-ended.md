# 2027-01-02. An INVALIDATED waits for the record of what its removal ended

An acknowledged INVALIDATE keeps out, behind a crash, each object that its own
removal ended. The rule's name in the code is REMOVED-STAYS-OUT, stated in the
module rules of `crates/kestrike/src/net/owner.rs`. The sentences of
`docs/durability-guarantees.md` that a change of 31 December had narrowed to the
versions an INVALIDATE names stand again in their older words.

**What was wrong.** The owner answered INVALIDATED on the commit of the coverage
page alone. Its removal ends more than the page excludes: a nonzero version
below the interval, a version above it that a full page no longer admits, and
the object of another key under the same fingerprint. Where a crash took the
record of such a removal with the journal's unflushed tail, the next start
installed the object again.

**The form: the answer waits for the record.** Where the page value that ends
the entry excludes the removed object, by the rule a warm load applies
(`Coverage::excludes`), the answer goes as before. Where it does not, the
entry's pair waits for the durable block of the removal's record in the tenure's
own journal, and the block goes ahead of its flush interval. The other form
was to widen the coverage page by the removed key and version. It was not
taken: it spends room in a page that can fill, a full page excludes every key
on it and so removes admitted versions anew, it writes a second page for a key
of another page, and it changes what a stored entry means for every later
reader of the page.

**The wait stands with the entry, ahead of its page write.** A pair that waits
for a record stands where a pair stands that awaits its removal, so a second INVALIDATE of
the entry, from any session, joins it and is answered with it. Its page write
starts behind the durable block, so the two waits run one behind the other and
not side by side. Reason: the pairs that await their removal already have this
place, its turn in the poll and its drop, so the wait adds no test to a poll
and none to the commit of a page. The cost is one page write behind the block
for an INVALIDATE of this kind, which is not the common one: an INVALIDATE
whose removal ends its own key at version 0 or inside its interval waits for
nothing new.

**A repeat is answered in its call, and asks the written page above its
interval.** The owner answers a repeat of an acknowledged INVALIDATE in the
call that takes its frame (COMMITTED-REPEAT of the same file), behind its
removal, and every word that says so stands. That removal could end an object
that the written page does not exclude, and a crash could take its record.
Above the interval the removal itself closes that: for a repeat,
`Fencing::spares` also leaves a version above the high end that the page value
of the tenure's acknowledged write does not exclude, so a page that is full in
memory alone ends nothing under a repeat, and the repeat has no removal there
to lose. Every other INVALIDATE keeps the rule of the page in memory. At or
below the high end, and for another key's object under the same fingerprint,
a repeat removes as before and is answered with the record unwritten: two
states that are not kept, below. Holding such a repeat as a pair would close
both and was not taken: the catalog's record on a repeat and three sentences of
the store runbook say that it is answered in the call that takes its frame
with no pair held, and no promise is made smaller inside this change.

**A lost block ends the tenure's INVALIDATE acknowledgments.** Where the block
of a waited record can never become durable, because the journal closed over
its open block, the volume's metadata halted or the storage closed, the owner
latches `Owner::refuse_mutations`, the latch it already takes when its journal
can record nothing more. The same latch falls where a waiting pair is dropped
with its record still awaited, as the stop of mutations of a planned drain
drops every held pair.
Reason: the removed object is out of memory, so a repeat of the INVALIDATE
finds nothing resident and a committed page, and would be answered from the
page. The latch refuses every INVALIDATE until the next start, also one that
would remove an object inside its interval. A tenure that resumes behind a
stop of mutations which dropped such a pair therefore acknowledges no
INVALIDATE until it restarts or hands over.

**Three states are not kept, and a case holds each.** An object that an eviction or a
replacement ended ahead of the INVALIDATE, with that removal's record not yet
durable, is no part of the INVALIDATE's own removal. The INVALIDATE finds
nothing resident, is acknowledged on its page, and the object is served again
behind a crash where the page does not exclude it. Closing it needs a lookup by
key over the removals under way, which the tree does not hold: the retired
slots stand in the order of their blocks and not by key. The case
`not_kept_a_version_that_an_eviction_ended_ahead_of_an_acknowledged_invalidate_is_served_again_behind_the_cut`
of `crates/kestrike/src/net/takeover_history_tests/removed_stays_out.rs` holds
the state, and the record's row names it. A wait for the newest recorded
removal of any key would close it with one word and was not taken: it would
delay the common INVALIDATE whenever any removal stood in an unwritten block.
The other two are the repeat's: a nonzero version at or below its high end that
was filled behind the first answer, and another key's object under the same
fingerprint. The repeat ends each and is answered in its call, and each is
served again behind a crash that takes the removal's record. The cases
`not_kept_a_version_filled_behind_the_answer_and_ended_by_a_repeat_is_served_again_behind_the_cut`
and
`not_kept_another_key_s_object_filled_behind_the_answer_and_ended_by_a_repeat_is_served_again_behind_the_cut`
of the same file hold them.

**A fourth state is not kept, and no case holds it.** The wait ends when the
record's block lies below the journal's durable end. A block that the device
loses behind its completed write, in the last completed command, reads as the
tail at the next load, as the row of the unflushed tail in
`docs/durability-guarantees.md` states, and a removal that stood by that record
alone comes back. No wait on the journal closes it, since the loss comes behind
the completed write, and an idle journal sends no later command that would turn
the hole into damage. The row carries the mark.

**A tenure whose removal appends no record holds nothing.** A removal appends no
record where the tenure's log is not required or where the object's own INSERT
had no record yet. A warm install requires the log at its commit
(`crates/kestrike/src/storage/volume/warm.rs`), so a warm tenure has no such
time: ahead of its log's open a removal is refused and the INVALIDATE is not
answered. A cold tenure's log is required from its first proven capture pass
(`Storage::cut_intact`); until then the store's record names no checkpoint of
it, a start behind its crash opens cold, and an unrecorded removal releases a
pass in flight, so no checkpoint that holds the removed object is published
behind it.
