# 2026-12-31. Shard format 8 holds the account of a dropped load, and its reader goes first

The account of a dropped load is the refusal and the cause of the load whose
checkpoint a cold fallback cleared. It stands in the shard record's
`Ancestry`, in the place of the suffixes of a record that names no
checkpoint. This build reads the account and shows it, and it writes over no
stored record that holds one. The clear that sets it is a later change, behind
every reader. Reason: the pair lived in the memory of the process that
cleared, so a clear whose reply was lost and a host lost behind its clear each
left an empty cache that named no reason. The store write that clears the
checkpoint can carry the pair, and then the two commit together. That claim
rests on STORE-CONTRACT, an external assumption.

(1) Format 8 is the 313-byte layout of format 4 with one byte for the refusal
and one for the cause behind it, 315 bytes for a record of any reach. The
encoder writes it for a record with an account and for no other. The decoder
refuses a named checkpoint, a cut, a suffix, `E = 0` and a cause that drops no
checkpoint. One length for every shape means that a record cut short decodes
as no other record. The decoder admits `E = 1`, where no drop can stand, since
a refusal would leave the shard unreadable to every process and no writer
stores such a record. This takes version 8, which the entry of 2026-12-24 on the
wide shard record in [Decisions](../DECISIONS.md) names as the next unused
one. The next unused shard version is 9. A new refusal or a new cause is a
format change of its own, since a build that does not know the byte refuses
the record. `kestrike-record` prints the account on a line of its own.

(2) The shard row declares reads of 2 to 8 and writes of 2 to 7.
`SHARD_SUCCESSOR_MAX` stays at 7, so `ShardRecord::storable` refuses a record
with an account, and a stored format 8 is a record that this build reads and
cannot rewrite. The plan, the reconciler, the waiting host and the deploy gate
treat it as they treat every such record. `storable` judges the record that a
write would store, and the record of a flip, a supersession or a first
checkpoint has an earlier format. So each exact-version write also asks
`Tracked::rewritable` of the record that was read, in `Client::may_replace`,
before any request. It compares with `SHARD_SUCCESSOR_MAX` and not through
`storable`, which the test plant of a narrow writer lowers:
`a-shard-record-past-the-last-lsn-parks-before-any-write` says that under that
plant a flip over a stored format 5 stores format 2.

(3) A restart issues its first device commands ahead of its bump, so a refusal
of the bump alone would come behind them. The restart, the takeover and the
single-reach restart therefore ask `rewritable` at their record check. They
end as `Records(Codec(Field))` with no store write and no device command, the
check that a record which the decoder refuses gives them, as a stored format 8
did ahead of this change. A park was the other form. It is not taken: it needs
a check of its own in three sequences for a record that no store holds before
a build that writes it.

(4) What was turned, and why: an earlier form of this change let each writer
carry the account over a stored format 8 while the build declared writes of 2
to 7. That made a clause of `recovery-records-v2-codec-and-successors` false,
by which the declared write range holds every format that a successor write
gives a stored record. The code gives way, and the clause stands as it was.
The carry in the writers, the successor rule for the account and the owner's
report of it come with the writer, in a build that declares writes of 2 to 8.

(5) Two other clauses of that record turn, since a format has to be readable
before any build writes it. Each old form is superseded:

- "this one, which declares reads and writes of 2 to 7", brought by commit
  `b21ac123a8408347acd4f6cccafa184ba8aeba71` on 2026-12-26, now reads "this
  one, which declares reads of 2 to 8 and writes of 2 to 7".
- "Version for a version byte disagreeing with its length and Length for any
  other length", brought by commit
  `2be151445c79b913aee2bef9fb81d8bad5097820` on 2026-11-30, now reads "Version
  for a version byte disagreeing with its length, as 8 at 259, 267 and 313
  bytes and every other version at 315, and Length for every other length".

Limits: no writer of this build makes a record of format 8, so each case over
the store plants one by a raw write, the gate's case puts one into its view,
and the codec cases include hand-written bytes.
