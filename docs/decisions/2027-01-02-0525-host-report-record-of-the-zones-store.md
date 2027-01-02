# 2027-01-02. One record of the zone's store holds the sealed report that a host's writer committed last, and no build reads it as a report source

A host's sealed report has a place in the zone's store. One record holds
one sealed report of one host, under a key of its own kind,
`Key::Report(Host)` of `crates/kestrike/src/storage/store/contract.rs`,
whose item key is `report#` and the host's number in decimal. Its bytes
are the report as the host's agent sealed it. The store opens no seal and
holds no report key (REPORT-OPAQUE there): no record codec of the store
client reads the bytes, a typed read of the key is turned down ahead of
any request (`typed` in `crates/kestrike/src/storage/store/client.rs`),
the watermark keeps no entry for them, and `kestrike-record` takes no key
of them. The record has no format of its own. Its bytes are of the
report's format family, which the deploy gate already reads.

This change lands the record as transport alone: the key, the host's
writer and a reader of records. No service installs the reader, in a lab
build as in every other. The reconciler service installs `NoReports` as
it did, and `crates/kestrike-reconciler`, the closed-gates rule and the
words of `ReportSource::latest` are untouched by it.

The writer's rule (`crates/kestrike/src/host/report_writer.rs`). The
writer stands behind a place for one seal, which the agent's caller fills
through the agent's report seam (`ReportSink` of
`crates/kestrike/src/host/agent.rs`); a delivery replaces the seal that
waited and sends nothing. The writer sends one request at a time and each
write on the version it last knew. Ahead of each write it takes the seal
the place holds, and that take is the moment of its choice; it keeps no
queue. A write of unknown outcome is settled by a read ahead of the next
write. With the record's version the writer keeps the boot and the
sequence of the seal it last read or wrote there, and a seal of that boot
whose sequence is not above them is dropped and counted, so the writer
puts no older seal of a boot over a newer one that it read or wrote. A
record of another boot is one it sets out to replace on its version; each
such change of boot is counted and said once, and the line says what the
writer read and what it sets out to do, not that a write committed.
Behind each attempt a writer that runs rests one pace, `PACE_US`, which a
`const` assertion holds below the floor of a zone's report period; a
caller that steps the writer by hand owes that rest. When the agent's
caller drops its end of the place, the run ends and drops the seal in the
place and the seal in its hand. The writer is a value its caller runs on
a thread of the caller's own: the kernel crate starts no thread and reads
no clock for it.

The reader of records (`crates/kestrike/src/failover/store_reports.rs`,
`StoredRecords`) answers each host's record as the store holds it at the
call's read: the bytes, no record, or why that host's read gave no
answer. It reads through a store exchange, at most 16 reads to a call. It
does not implement `ReportSource`, and no function of the tree hands it
to a zone loop.

What the record is at a read. It is the seal of the writer's last commit.
The host may have followed that seal by newer ones, for a time that
nothing in this change bounds, also while each read of the record shows
an advance over the read before: a seal waits for the write that is out,
for the rest, for a settling read and for the write that carries it, and
a write can end with no answer and commit nothing. A case holds one such
history under a clock that it steps
(`the_record_is_late_by_a_time_nothing_bounds_while_each_read_shows_an_advance`
in `crates/kestrike/src/failover/store_reports_tests.rs`). A read of the
record is therefore no read of the newest report its host has sealed,
which is what a read of the loop's report source returns (the entries of
2026-12-24 and 2026-12-26 in `docs/DECISIONS.md`, and "A tick that runs
over" in `docs/agents/reconciler.md`).

What a later change brings ahead of an install. A change that gives a
service a reader of these records as its report source owes two things
first, and this change designs neither. One is a proof, which the loop
itself checks at each read, of how old the seal is that it reads, so
that a seal which its host has long followed by newer ones nominates
nothing and answers for no silence. The other is the raise of the fence
mark's ceiling in a change of its own that lands ahead of it, as the
entry of 2026-12-29 under "Failover rollout" in `docs/DECISIONS.md` asks
of the change that gives the service a report source in the place of
`NoReports`. The same change settles what stays open here on the
reader's side: an exchange that answers a call's reads in another order
than it was asked, which the reader does not check, and what a reader of
reports makes of two boots that write under one host number at once.

Reason. The loop's evidence of a lost owner host needs the hosts'
reports, and the store is the one medium that a host and the zone's
service both reach, that answers while a host is dead, and whose
conditional write orders one host's commits without a clock. Landing the
transport apart from its use keeps each promise that a report source owes
as it stands until a change can meet it.

Rejected:

- A service of a lab build that installs the reader. A build that reads
  reports is a service with a report source, whichever cfg compiles it,
  and the standing entries bind for it.
- A bound on the record's lateness made of the writer's pace and the
  store's deadlines. A bound on the writer's side holds no promise about
  what a read returns: the history above stays inside every such term
  and is late at each read.
- A check of the report's seal time against the service's wall clock,
  inside the reader. It is a design of the proof that the installing
  change owes, and it brings a second clock.
- A key formed as text beside the reader, with no variant of the store's
  key. The writer would stand outside the `Store` trait and the store's
  classes would not know the record.

Limits, and what this change leaves open. No program of this tree starts
the writer: the supervisor's call of it, with the host's number, its key
and the table of a pair of hosts, comes with a later change, and that
change reads that the writer's thread ended, which a store call that
unwinds brings about. No case runs the writer or the reader against a
table of the store's production class; a case of `crates/kestrike-aws`
holds that a report record is stored under its item key and read
strongly consistent. No policy file and no role is written.

The soak's local store holds the record under the file name `report-`
and the host's number, and that name stands in no family of its staged
records (`crates/kestrike/src/soak/store.rs`). Two things follow for a
staging entry `report-<host>.tmp` in a store directory, and both are
open:

1. The store's open keeps every such entry, an empty one too, and
   `kestrike-bind --move-kept` lists none. A person removes it by hand,
   while no process holds the store open.
2. A staging entry that stands under that name lets each later create of
   that host's record end `Unknown`. The writer goes on: it reads behind
   each such write, counts each and says the kind once
   (`a_create_of_a_report_s_record_over_a_staging_entry_that_stands_ends_unknown_at_each_attempt`
   in `crates/kestrike/src/soak/store_tests.rs`).

No program of this tree starts the writer, and the change that starts it
owes an answer to both ahead of its landing.
