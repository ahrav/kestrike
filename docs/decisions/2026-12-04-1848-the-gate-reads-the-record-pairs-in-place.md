The deploy gate's cap and exclusion check, `failover::rollout::room`,
takes the shard records' `(owner, standby)` pairs as
`impl IntoIterator<Item: Borrow<(Host, Option<Host>)>>`, and
`Observation::pairs` returns an iterator over the observation's records
where it collected a `Vec`. A caller that makes one check, the handoff's
admission, `Gate::deliverable` or `Gate::retry`, hands `room` that
iterator, so its check reads the pairs in place. `Gate::tick` hands its
candidates' checks a `Collected`: the first candidate that reaches the
pair loop of `room` collects the pairs once, into a `Vec` sized by the
observation's shards, and each later candidate of the tick reads that
slice. `Gate::check` and `Gate::check_in_place` keep a `pairs`
parameter, now the source of the pairs, and pass it on. The planted
branch `Plant::BothInFlight` stands at the refusal of a pair, where it
ran `room` a second time ahead of the pairs. Reason: `room` alone read
the `Vec` of the pairs, in order. Each handoff's admission, delivery
check and retry built a `Vec` for its one check, and paid an allocation,
a reallocation at each doubling past four records and a free for a walk
the records already allow; read in place, such a check allocates nothing
for the pairs. A wave tick built one `Vec` ahead of its candidates,
whose checks shared it, and built it also where every candidate stops
ahead of the pairs, as one does that waits on the canary or is refused
at a cap. With the pairs read in place by a tick's candidates too, each
candidate that came to the pairs walked the records, and that walk costs
more than the walk of the slice did: the measure read a tick of many
such candidates over many records slower than before the change. A
change made for speed does not stand where it slows a path, so the tick
keeps a `Vec` for its candidates and builds it when the first of them
comes to the pairs, in one allocation. A tick whose candidates stop
ahead of the pairs builds none, and no tick walks the records more often
or allocates more than it did. The observation is borrowed unchanged for
the whole tick, so either source yields the pairs the `Vec` held, in
shard order, and `room` answers the first refused pair as before, with
the caps read ahead of the pairs. Four other forms were weighed. Pairs
read in place by a wave tick's candidates as well give `room` one source
and take the parameter off the two functions between; that form was not
kept, for the slower tick named above. A slice kept in the observation
moves the allocation into the zone loop's tick and keeps it. A fixed
array needs a bound on a zone's records on the stack and still copies
each pair. An item type of `(Host, Option<Host>)` by value alone is the
plainer bound; it was not taken because the tick's `Collected` and the
Kani harness of `room` (`failover/rollout_kani.rs`) pass references, and
the harness, which compiles only under the prover's build, would rewrite
its call. With `Borrow` the harness stands as it is and proves the same
loop over a slice; the cost is a wider bound, under which the tests pass
their arrays by value, since a borrow of a value that itself meets the
bound is one clippy refuses. The planted branch moved because an
iterator is read once: it now reads the rule's refusal where the rule
finds it, which also takes a thread-local read off every unplanted call
in test builds. Pull request #2983 records the measures, with their
command, host and commits.
