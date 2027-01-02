# 2026-12-31. `reset --config FILE fresh` seeds a fresh volume's records in the table, and no other word seeds

Behind its reset and under the same owner lock, a lab build's
`reset --config FILE fresh` creates the volume's record with the layout
that a start plans and the record of shard 1 at generation 1 with the
configuration's own host as the owner (`lab_seed`, from
`crates/kestrike/src/host/owner_store.rs`). Ahead of the reset it holds
the host to the file: it refuses a file whose own host is another
instance than the host reads as, and mappings that are not this host's
from this boot. It sizes its coverage pages ahead of the lock and judges
the mappings under the lock, so a seed refused ahead of its reset has the
reset remove nothing; the lock's acquisition sweeps the directory's
staging entries and tells what it removed on lines of its own, and the
table's refusals of a seed stand behind the reset. Behind a
seed that created nothing it holds the standing volume's record to its
shard and layout, to the host's one attach as its whole history where the
shard's record reads `E = 0`, and the host's live attach in it to its instance.

The seed's shard record states the mapping's reach, which is `Shared`:
a mapping of a single reach is seeded by no build, since the session
turns it away, and the table's open, which the seed word calls with the
mapping it read, turns it away ahead of every request. No word of the
program removes a record of the table: a
reset sends the table nothing, a seed cut between its two creates is
completed by no later seed, and the next cycle takes a table's name that
no cycle used.

The seed plans the configuration as a start with no record does
(`Plan::starting`). That plan is one owner's over the whole device, so it
refuses a configuration of several owners, whose run writes its ranges'
first records into the file store.

Reason: the seed binds the own host's first attach to an instance, so a
file copied from another host must not seed; and a refusal behind the
reset leaves a host with its local records gone and nothing seeded, so
each refusal the word can ask ahead of its reset is asked there, the
table's open among them, and the create's own turn-downs stand behind
it. The word asks those of the create: two reads ahead of the reset
would show them as well, and the word sends none.

This replaces no decision.
