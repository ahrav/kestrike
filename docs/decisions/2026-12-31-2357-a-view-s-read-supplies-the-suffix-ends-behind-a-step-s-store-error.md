# 2026-12-31. Behind a suffix step's store error, the next view's read supplies the log's ends and the volume's certain end

A suffix step (`storage::checkpoint::suffix_step`) returns a store error
ahead of any apply, and such an error can follow a write that committed.
The duties (`host/duties.rs`) now take the ends of the tenure's suffix
from the next view that they adopt as their read, behind every store
error of a step and behind any other refusal of a step that left an end
unlanded. On the turn that adopts that view, the owner thread tries the
capture mutex once. A try that takes it raises the log's certified and
reserved ends to the ends the view read (`Duties::land`); behind a try
that finds it held, those ends stay owed to the turns behind. On the
same turn, whatever the try finds, the duties raise the volume's certain
end, under which retired slots return, to the certified end of that read
(`Owner::certify_to`). No write of the shard record goes out for it.

A step that goes out over that read sends no write for an end that the
read holds, whichever of the two takes the log first. Where the owed try
found the capture mutex held and the step's sample on the store lane
finds it free, the step takes the ends that its base read holds for the
tenure's suffix into the log at that sample, behind the sample's tests
of the pair, the layout and the bounds, and only then asks which end is
due (`step_bounded` in `crates/kestrike/src/storage/checkpoint.rs`). The
same holds for every step over a committed read, so a step behind a lost
apply writes none of that apply's ends again. A step writes for an end
that its read does not hold, as before.

Before this, the log's ends moved only behind an acknowledged commit of
the tenure's own write, or behind a view where a step had lost a try of
the capture mutex. Behind a write that committed with a lost reply, the
log stood below the store until a later step wrote the same ends again,
and the volume's certain end stood where the last adopted write had put
it.

Reason: a view's read of the shard record is a read of what the store
committed, so the rule that the log admits no further than the store
records holds for it as it holds for an acknowledged write. An end the
store already holds needs no second write, and until the log takes it
a fill or a logical removal is refused that the store's record admits.

What stands as it was: a write that did not commit moves no end, since
the view then reads the ends the log holds. The log raises its certified
end no further than its durable prefix and its reserved end no further
than its capacity. Retired slots return under the lower of the certain
end and the journal's durable prefix. A view that the duties do not take
for their read supplies nothing.

This replaces a clause of each of two entries of 2026-12-27 in
[Decisions](../DECISIONS.md), where the step's write committed. The
entry that opens "Behind a suffix step's store error the duties send one
view and one step ahead of their periods" says that the step behind the
view "commits over that read". The entry that opens "A store step raises
the certified and the reserved end of the tenure's suffix by one
conditional write" says that the certification waits for "the step at
the period, whose commit settles the record". Where the write committed
ahead of the view's read, the view supplies its ends as stated above,
and neither end waits for a later step's commit. A write that commits
behind that read stays under the limit that the first of the two entries
states: its ends wait for the view behind the next step's failed version
condition, or for the next step that commits. The write itself still
moves no end of the log; the view that the duties take for their read
does.
