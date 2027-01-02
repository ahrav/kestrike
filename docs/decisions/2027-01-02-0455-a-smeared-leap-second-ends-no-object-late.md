# 2027-01-02. On a smeared scale the load counts the true time since a pair's reading, by a table of the month ends that carry a leap second

A smeared leap second changes the rate of the calendar's labels for the 24 hours
around a UTC month end, and an inserted one slows them. The load took the labels
between a pair's reading and its own reading as true time. Behind an inserted
second it therefore gave an object up to one second too much, for each such smear
that the object's life had met. The clock contract's rate bound is on the steady
clock, and a writer or a next owner can use all of it, so it covers no part of a
smear. The code gives way and the contract keeps its words: a sentence that asked
more of a host's clock would let an object be served late on a host that keeps the
contract as it is written.

**What a stored pair says.** `deadline_ns` less `lifetime_ms` is the label of the
writer's reading, and `lifetime_ms` is true time from there on. Both are exact.
Their sum is the label of the object's end only where no smear lies between. So the
writer and the format stay, and `Recovery::deadline` in
`crates/kestrike/src/storage/portable/recovery.rs` takes the life left as the
lifetime less the true time that has passed since the reading. A smear that lies
ahead changes nothing. A pair of an older build has the same two fields with the
same meaning, so the load treats every pair alike.

**The table.** A leap second falls at the end of a UTC month and nowhere else.
`LEAPS` in `crates/kestrike/src/storage/portable/clock.rs` names the month ends that
carry one, with its sign, and the date up to which every other month end is known to
carry none. It supposes a linear smear, from noon UTC ahead of the month end to noon
behind it. The contract's scale says "smeared" and names no hours, so on a host that
smears over others an object can be served past its life by up to one second. The
entries and the date come from `leap-seconds.list` of the International Earth
Rotation and Reference Systems Service, in the edition of 6 July 2026 that expires
on 28 June 2027. Its last leap second is the one inserted at the end of 2016. A load
asks the table once. Where no month end that a life can have met carries a second or
is unknown, each pair converts as it did before.

**What it costs.** Where the table knows the month ends, a life gives up nothing
for a smear but the rounding of a nanosecond, and the client guide's list of what
ends an object sooner behind a load (`docs/agents/hosted-client.md`) holds by its
bytes. A month end past the table's date can hide an inserted second. There the
load takes the most that it can hide: the part of a second that has passed inside
its 24 hours, and a whole one behind them. Where no second came, the object ends
that much sooner than the list says. So a build that runs past noon of 30 June 2027
needs a newer edition of the table.

**A label that has passed ends a life.** The labels of a removed second run ahead of
true time, so a life can outlast its stored end by up to one second, and a load that
reads ahead of that end gives the object its full life. A load whose reading has
reached the stored end finds the pair expired, as it did before, though up to a
second of its life is left. The guarantee on the membership at a withdrawal
(`docs/durability-guarantees.md`) says that an entry is omitted where its deadline
lies at or below the earliest bound of the load's reading, and the units of an
omitted entry are freed on the word that no later load judges it alive. Both hold
while no pair lives behind a label that has passed. No leap second has ever been
removed.

**A way back.** An older build takes the labels that passed as true time. Under it
a pair whose life has met an inserted second is served late again, whoever stored
it, and no warm start of either build changes the pair. By the table no second
comes before 30 June 2027.

**Not taken:** the label of the true end in `deadline_ns`, by the same table at the
writer. Two conversions would have to agree on one table, and a pair of an older
build would say another thing with the same bytes.

**Superseded.** The first form of this change had no table. The writer took one
part in 86,400 of a lifetime, rounded up to a millisecond, off both stored fields,
and the load took the same part of the stored lifetime off the label time that was
left. No object outlived its deadline under it. But no label says whether a smear
is near, so every object paid both parts on every day, about two seconds for a day
of life. The client guide's list names no such part: on a day with no leap second
an object ended sooner than the guide says. The list stays, and both parts went.

The stepped scale is unchanged, its allowance at both ends included. So are the
contract's bytes, the pair's format and every answer where no smear has passed.
