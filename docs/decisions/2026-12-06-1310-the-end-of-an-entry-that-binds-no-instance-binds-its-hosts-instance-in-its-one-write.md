The end of an attach entry that binds no instance is an end that binds: the
one exact-version replace of `Reconciler::end_attach_bound` moves the entry
to ended and binds the instance the zone loop's directory lists for the
entry's host. `end_binds` of `failover/reconcile.rs` states when: the entry
is a live attach that binds none, no foreign key pins it, and no attach or
ended entry of the record binds that instance. `Zone::ends` plans that end
for an entry in the stuck set alone, and only where the end has an instance
to bind. The plan decides that once, from the directory and the volume
record the end step reads: where the directory lists no entry for the host
or the instance is bound it plans no step for the entry and names its host
in `Plan::refused`, and `ZoneLoop::actuate` reports `Alarm(Binding)` on an
`End` of that host on every tick outside warm-up, for which no step runs.
Under warm-up the plan withholds every line, this one included, and the
status shows `holds.warm_up`. The end step (`ZoneLoop::end`) reads the
host's directory row again, waits where it changed behind the survey, and
keeps its own alarm, with no write, for a plan that hands it an entry with
no instance to bind. `end_ready` and `Reconciler::end_attach` stay as they
were, so a lost or draining host's entry that binds none still takes no end
(DRAIN-YIELDS) and the capacity end takes none. The volume record's
successor rule admits the move the one write needs: its host's live attach
that binds no instance may take its first instance in the write that ends
it, as it could while it stayed an attach (BIND-AT-ATTACH). In the same
change a sighting of `ZoneLoop::stuck` starts at the first survey that shows
the entry's instance in a row or finds the entry in any state but waiting
for its first attach request, so an entry on its own census slot that can
take no request, the slot at an earlier target or the record one the attach
step refuses, has a clock. Reason: an entry that can never get a request has
no exit but its clock, and the stuck set could not end an entry that binds
no instance, because `end_ready` refuses it. That refusal keeps a rule worth
keeping, named END-BINDS here: every ended entry names the instance its
detach witness and its gone mark are judged against. An entry ended with no
instance would never turn gone, its host's attachment would stay listed with
no step to detach it, admitted by the owner's poll only through the owner's
own lookup of the host, and its host's own entry would close every later
attach of it. Three forms keep the rule. Binding the entry in a step of its
own and leaving it live turns it into an entry the attach step requests,
which is no end and needs a new step in the plan. Two writes in the one end
step, the binding and then the end, use two moves the successor rule already
admitted and leave the rule alone, at one more round trip of the end and a
state between the writes in which the entry is live, bound and requestable.
One write is the form taken: the binding and the end commit together or not
at all under the one condition on the record the step read, and an end costs
the round trips it cost before. Its price is the successor rule's new move,
which the catalog had stated as a refusal (an instance bound to an attach as
it ends). The move ends in a record that the two admitted moves reach in two
writes, so it puts no record within reach that was out of it, and the rule
still refuses a bound attach's instance changed as it ends, an instance
given to an entry the record already holds ended, and one given to an attach
that a later event of its host hides. The instance read is safe to bind
because a chain of admitted directories never gives a host another instance
(ONE-IDENTITY); the step's second read of the row covers a directory the
loop admitted behind the survey. The refusal is the plan's and no step's
because a step that alarms stops its shard's later steps for the tick and is
charged a write: an `End` planned on every tick for an entry it can never
end would hold back the release of another host's ended entry, the shard's
reservation and its capacity end for as long as the record stands, each of
which runs without it. The line that names the host stays, as the entry's
one signal past the bound, and the hosts `Zone::incumbent` and
`Zone::crowded` read as ending leave the entry out. The plan takes the
binding end as stuck alone because the clock is the exit of last resort: a
lost or draining slot host already yields its slot, and its entry that binds
none either is bound by the next standby's attach record or, off its slot,
is sighted and ended by its clock, which costs `attach_stuck_us` of one live
place on a volume that holds such an entry.
