# 2026-12-31. Shard format 8 holds the account of a dropped load, and its readers go first

The account of a dropped load is the refusal and the cause of the load whose
checkpoint a cold fallback cleared. It stands in the shard record's
`Ancestry`, in the place of the suffixes of a record that names no
checkpoint. This build reads the account, keeps it and reports it. It
introduces it into no store: the clear that sets it is a later change, behind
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
the record.

(2) The shard row declares reads of 2 to 8 and writes of 2 to 7. The declared
writes are the formats that a build may introduce. `ShardRecord::storable`
reads one record and cannot tell a carried account from a new one, so its
ceiling is `SHARD_STORED_MAX`, 8, and it admits format 8. NO-NEW-ACCOUNT
refuses the introduction where both records are at hand: each exact-version
write, single or in a batch, refuses a record whose account the read lacks or
holds otherwise, before any request. The entry of 2026-12-26 on the journal's
last LSN says of `storable` and `within_limit` that they bind the next format.
For format 8 `within_limit` binds nothing, since the record holds no cut and
no suffix, and `storable` binds the format after it. A build that reads format
8 and could not store it was the other form. It is not taken: such a build
could start no tenure over a record with an account.

(3) The following writes keep the active volume and carry the account:
the bump, the bound bump, the takeover, the designation, both label writes,
the naming, the removal and the retirement of the spare, the two confirming
writes and the rewrite of the chain. The write that names the next checkpoint
ends it, whether or not a sealed report carried it. A flip and a supersession
end it as well, since it speaks of the volume that they leave. Where the
checks ahead of it pass, `ShardRecord::succeeds` refuses as `Ancestry` a
successor with no checkpoint that changes the account and one with a
checkpoint that holds an account. The invariant kept: each update of an
existing shard record is conditioned on the version read. The checkpoint drop
also checks that the read matches the owner's tenure. The owner, a standby
that takes over and the reconciler that names or retires a spare write it so.
`cleared` and the watermark's checks read no account.

(4) The entry of an attach that opened cold reports the account of the shard
record that its own tenure's restart or takeover completed on, from the first
entry and for the whole attach. The start-up fills a field of the owner from
that completed read, and the field goes ahead of the host's recovery status.
No other copy in the memory of a host does. Where the record holds no
account, the entry reads the recovery status, as before. `kestrike-record`
prints the account on a line of its own.

(5) The deploy gate counts a stored format 8 as one that a build writes where
the build's listed READ range holds it (`writes` in
`failover/rollout/gate.rs`). For every other format the listed write range
decides, as before. The gate asks whether the target build leaves the shard
alone, and a build that reads format 8 does not: it writes the account back as
it read it. This rests on a rule for every later build: one that reads format
8 keeps an account. A gate that read the declared writes alone was the other
form. It would refuse a restart toward this build, a rollback among them,
until the cold tenure's next checkpoint, and a rollback is wanted most where
the new build fails to publish one. A digest that no release lists still
counts for formats 2 to 4 alone.

The admission says nothing of the grade. The entry of an attach that opened
cold reports the account's refusal for the whole attach, and the gate grades a
refusal on a renewed tenure `LoadDamage` with the action's checkpoint reading
set or not (`unhealthy` in `failover/rollout/grade.rs`). So a restart that
the gate admitted over a stored account, and that completes on a cold open
over that account, halts the wave as `load-damage`, also where the drop is
older than the action. The gate keeps nothing that tells an older drop from
the restart's own, and it halts on both. A restart that follows its plan does
not reach that halt: the planned withdrawal follows a write that names a
checkpoint (W2 in `failover/planned/machine.rs`), that write ends the account,
and the restart then loads warm. The halt stands for a restart whose owner
ended without that withdrawal. What the gate answers under the halt stands in
RB-wave under "The code at step 5": a `Resume` latches it again while a fresh
report holds the reading, and a `Rollback` of another release id is accepted
behind an `Abandon` of the halted restart, which step 7 of that runbook holds
to its proof. A grade that skipped a refusal beside a cold open where the
reading is unset was the other form. It is not taken: it would release a
restart whose own warm load was refused over a checkpoint that no tick read,
and it would change the wave grade's rule under its version. An account that
names its dropping tenure could tell the two drops apart. That is a further
shard format, and it is left to the change that stores the account.

Limits: for an owner's restart, the stored-format check accepts a version in
the target's listed writes. For stored 8 a listed read of 8 also suffices;
reads and writes of 2 to 7 fail that check, as does an unlisted restart
target. This build can write back the account it read but cannot introduce it.
The store and cold-open cases seed records; the gate case inserts a record
into its view, the next-record comparisons use records in memory, and the
codec cases include hand-written bytes. The gate case of the halt writes the
cold entry's fields by hand: no case runs an owner over a seeded account into
the gate.
