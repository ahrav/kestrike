# 2027-01-02. A shard record that names a standby holds the resume of a first acquisition

The admission of `Fresh::resume` refuses a shard record that names a standby
(`Fresh::admitted` and `Hold::Standby` in
`crates/kestrike/src/failover/fresh_resume.rs`). The term is the admission's
last. It stands behind every read, every refusal and every rerun that the
admission had, its own Report among them, and directly ahead of the bump.
`Hold::rerun` gives the hold no rerun: `recover` keeps the restart's own
`Unheld` exit, and the start parks.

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

Why the term is last. A start that the admission ended before the term
existed ends the same way with it: a record that another term refuses ends as
that term ends it, with the Report that term sends and the rerun it gives. So
a read that returned no answer beside a named standby ends for its rerun and
does not park. Ahead of the other terms the hold would take the place of
those reruns, and a park waits for a person where a rerun waits for nobody.
One end is new: every other term passes and the record names a standby. That
start sends the admission's one Report, which changes nothing on the device,
and parks with no bump, no store write, no Register and no Acquire.

What the term covers. It judges the version of the shard record that the
admission read, and the bump is an exact-version write on that version, so a
standby that is named between the two refuses the bump. The term does not
cover the rest of the activation. Behind the bump the resume reads the volume
record once more, behind its fresh Report, and it reads the shard record
again only where its Confirm loses its first write; that reread holds
`(g, owner, E)`, the active volume and the checkpoint (`Fresh::confirm` in
`crates/kestrike/src/failover/fresh.rs`) and no standby. A fence of page 0
that the ended first start left in flight can land behind the resume's last
read of the volume record. The reconciler can then attach, enroll and name a
standby, and the resume writes the designated record back, fences over the
late fence and returns its tenure beside the standby. The resume had that
order before this change. It gives no second owner a tenure, and it stays as
it is.

What a caller sees. Through the writers of this tree a record names a standby
only behind a page 0 that is fenced at the record's generation
(OWNER-FENCED-BEFORE-STANDBY in `crates/kestrike/src/failover/fresh.rs`), and
there the admission's page term holds the resume, as it did before. A start
whose end changes is one over a record that names a standby beside a page 0
with no fence of the generation, with every other term passing: it parks
`unheld` where it served. The park publishes its status, `hold-no-holder`
pages, and the section "A restart that finds nobody holding" of
[RB-blocker](../runbooks/failover/RB-blocker.md#a-restart-that-finds-nobody-holding)
names the two steps that a person takes.

The tenure model (`quint/tenure.qnt`) keeps its text. Its admission reads no
standby, so it passes a resume that the code holds: the code refuses more than
the model there, and no check of the model shows the hold.

Cases, in `crates/kestrike/src/failover/fresh_resume_tests.rs`: the row "a
named standby that holds no attach in the volume record" of
`each_admission_term_holds_the_resume_with_no_write_and_no_register_or_acquire`
and of
`a_hold_reruns_behind_a_read_that_returned_nothing_or_one_holder_and_parks_behind_every_other`;
`a_named_standby_changes_no_hold_no_report_and_no_rerun_of_another_admission_term`,
which names a standby beside each other row of the admission table and beside
each fence of page 0 that holds the resume; and
`a_standby_designated_behind_the_resume_s_last_volume_read_stands_in_the_record_the_resume_closes`,
which runs the reconciler's attach, enrollment and designation behind the
resume's last read of the volume record. In
`crates/kestrike/src/host/first_end_ends_tests.rs`,
`a_start_whose_resume_holds_on_a_named_standby_parks_behind_its_report_and_keeps_each_rerun`
runs the start through `host::recover`. Limits: the store and the reservation
table are doubles, the rows that name a standby with no attach write their
record past the store client's successor rule, and the late fence of the
designation case is a write parked at the store double.
