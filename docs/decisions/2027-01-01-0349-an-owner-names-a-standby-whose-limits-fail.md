# 2027-01-01. An owner names a standby whose stated limits fail against its own

An owner compares the limits that its named standby states in the volume
record with its own storage's in each view that reads both records
(`Duties::judge_standby` in `crates/kestrike/src/host/duties_roll.rs`).
In the view in which the answer changes it writes one line to the sink
of its recovery line (`turn` in `crates/kestrike/src/host/serve.rs`):

- `standby-lacks` names the standby's host, the first limit that fails
  and both values;
- `standby-holds` says that no limit of the same host fails any more.

`StatedLimits::holds` in `crates/kestrike/src/failover/records.rs` stays
the one comparison. A planned transfer asks it as before, and
`StatedLimits::lacks` names the limit by asking it.

Reason: each host states `volume_bytes` in a file of its own, and no
program said that a standby's states less until a takeover showed it. In
the case
`a_takeover_by_a_standby_of_fewer_payload_units_starts_cold_where_the_checkpoint_passes_its_end`
the owner's checkpoint ends at payload unit 49 and the standby's storage
holds 40. The standby's load is refused, the cold fallback drops the
checkpoint, and the standby serves none of the 48 objects. Over a
checkpoint that ends below its own end the same standby serves every
object.

Not taken: a refusal at the standby's start. The plan is vetted ahead of
the takeover's write, so a refusal there leaves the shard with no server,
also where the load would have come up warm. A line costs no service, and
it comes while both hosts live and the file can still be corrected.

Limits: a standby that states no limits is not compared, and a target
planned for `nvme` or `hdd` states none. A standby with room for what is
cached can fail the comparison, which reads limits and no checkpoint. The
line raises no alarm. Each tenure says it anew, and a view that reads one
of the two records alone keeps the last answer. The owner reads the shard
record and the volume record one behind the other, so where a host is
designated or restates its limits between the two reads, one view can name
a lack that no moment held, and the next complete view writes the other
line. A caller that steps the owner and its duties by hand, and not by
`turn`, has to take the word itself, and a word not taken is lost with the
tenure. The line speaks of what a standby states and not of what its host
has. The owner keeps one host that it named short: where it names a second
one, the first gets no `standby-holds`.
