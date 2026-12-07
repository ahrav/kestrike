The volume record's successor rule refuses a write that gives an entry an
instance which another attach or ended entry of the successor binds
(`VolumeRecord::events_follow`, `VolumeRecord::binds_alone` in
`crates/kestrike/src/failover/records.rs`). It asks this of the three
moves that let an instance onto an entry: a host's live attach that takes
its first instance as it stays an attach (BIND-AT-ATTACH), the same in the
write that ends it (END-BINDS), and a new event that arrives bound. The rule
judges the move and reads the successor: an entry whose instance stays is
not judged again, so a stored record that already holds two entries on one
instance keeps every successor that gives that instance to no further entry,
the gone mark of one of the two among them; a gone entry's instance is free,
so its host's next attach may bind it (ATTACH-AFTER-GONE); two entries that
take one instance in one write refuse each other; and an entry may take an
instance in the write that marks its holder gone. The two writers that give
an entry an instance leave that question to the rule on a write that
commits: `standby_successor` asks `bindings_hold` of the record it read with
each live attach bound, ahead of the entry it pushes, and leaves that
entry's instance to the rule, and `ended_bound` asks nothing of the
instance. `Reconciler::record_standby` and `Reconciler::end_attach_bound`
run their own walk behind the rule's refusal alone and return `Conflict`
where it finds the shared instance (`binding_refusal`), so each keeps the
refusal it had. `end_binds` keeps its clause for the plan and the step's
survey, which refuse ahead of the step's reads. The binding-end model
`quint/endbind.qnt` states the clause in `follows`, holds the invariants
`OneEntryBindsAnInstance` and `WitnessHolds` in `safety`, and loses the
reach case of a gone mark that refuses over a moved entry, which no state of
the model reaches under the clause. Reason: instance bindings are unique
across the attach and ended entries of a record by design, since the detach
of an ended entry's instance would otherwise detach the attachment another
entry admits, and an ended entry whose instance a live attach shares takes
no detach witness and no gone mark while that attach lives. Each production
writer refused such a successor itself, and the rule that judges every
writer at `Client::replace` asked nothing of the instance a move gives, so
the property rested on each writer's own check. Judging the state instead of
the move would refuse every later write of a record that already holds a
shared instance, the write that cures it included. The clause stands behind
the test that the instance stays, so a retained entry that keeps its
instance runs none of it, and a write that gives an entry an instance pays
one pass over at most `MAX_EVENTS` entries for each entry it binds. The
writer's refusal and the rule's both stand ahead of the one store request
with nothing between them, so a write that commits needs that pass once,
from the rule that judges every writer, and the writer's own walk is kept
for the refused write, where it names the refusal: a refusal of the rule
reaches the zone loop as an alarm and a `Conflict` as a wait. The rule
judges the number, the kind and the binding of each new event in one pass,
where it took two for the numbers and the kinds, so that a write that gives
no entry an instance costs no more instructions than it did before the
clause.
