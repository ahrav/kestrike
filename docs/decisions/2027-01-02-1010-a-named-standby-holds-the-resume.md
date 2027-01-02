# 2027-01-02. A shard record that names a standby holds the resume of a first acquisition

The admission of `Fresh::resume` refuses a shard record that names a standby
(`Fresh::admitted` and `Hold::Standby` in
`crates/kestrike/src/failover/fresh_resume.rs`). The term stands behind the
tenure term, in the order in which the two records are read, so it refuses
ahead of the bump, of every store write and of every device command, the
admission's own Report included. `Hold::rerun` gives the hold no rerun:
`recover` keeps the restart's own `Unheld` exit, and the start parks.

This narrows the first choice of the entry of 2026-12-25 in
[the decision record](../DECISIONS.md) that opens "A first acquisition whose
process ended between its acknowledged bump and its Acquire is finished by
`Fresh::resume`": the admission gains one term and loses none. Every other
choice of that entry, and the entries of 2026-12-28 and 2026-12-29 on the
resume and on the closing write, stand as they are.

Reason. The form that was ruled for the resume lets a start finish the
acquisition only over a shard record that names this host owner of this
active volume "with no standby". The admission read no standby of the shard
record. It held on a standby's attach in the volume record (`poll::resumed`),
and over a record that named a standby whose host held no attach it bumped,
registered and acquired. The other way to settle that difference was to keep
the admission and to state why a standby that the record names and that holds
no attach can neither hold the reservation nor serve. It was not taken: the
ruled list names the term, and the term admits nothing that the admission
refused before.

What a caller sees. Through the writers of this tree a record names a standby
only behind a page 0 that is fenced at the record's generation
(OWNER-FENCED-BEFORE-STANDBY in `crates/kestrike/src/failover/fresh.rs`), and
there the admission's page term held the resume before as well. Such a start
now holds at the record, with no read of page 0 and no Report. A start whose
end changes is one over a record that names a standby beside a page 0 with no
fence of the generation: it parks `unheld` where it served. The park
publishes its status, `hold-no-holder` pages, and the section "A restart that
finds nobody holding" of
[RB-blocker](../runbooks/failover/RB-blocker.md#a-restart-that-finds-nobody-holding)
names the two steps that a person takes.

The tenure model (`quint/tenure.qnt`) keeps its text. Its admission reads no
standby, so it passes a resume that the code holds: the code refuses more than
the model there, and no check of the model shows the hold.

Cases: the row "a named standby that holds no attach in the volume record" of
`each_admission_term_holds_the_resume_with_no_write_and_no_register_or_acquire`,
and the same row in
`a_hold_reruns_behind_a_read_that_returned_nothing_or_one_holder_and_parks_behind_every_other`,
both in `crates/kestrike/src/failover/fresh_resume_tests.rs`. Limits: the
store and the reservation table are doubles, and the row writes its record
past the store client's successor rule.
