# 2027-01-02. One record of the zone's store holds a host's newest sealed report, a writer keeps it, and a lab build's service alone reads it

A host's sealed report reaches the zone's reconciler through the zone's
store. One record holds one host's newest sealed report, under a key of
its own kind, `Key::Report(Host)` of
`crates/kestrike/src/storage/store/contract.rs`, whose item key is
`report#` and the host's number in decimal. Its bytes are the report as
the host's agent sealed it. The store opens no seal and holds no report
key (REPORT-OPAQUE there): no record codec of the store client reads the
bytes, the watermark keeps no entry for them, and `kestrike-record` takes
no key of them. The record has no format of its own. Its bytes are of the
report's format family, which the deploy gate already reads.

The writer's rule (`crates/kestrike/src/host/report_writer.rs`). The
writer stands behind a place for one seal, which the agent's caller fills
through the agent's report seam (`ReportSink` of
`crates/kestrike/src/host/agent.rs`); a delivery replaces the seal that
waited and sends nothing. The writer sends one request at a time and each
write on the version it last knew. At each write it takes the seal the
place holds at that moment, and it keeps no queue. A write of unknown
outcome is settled by a read ahead of the next write. Where the record
moved, the writer reads it: a record of its own boot with the held
sequence or a higher one is done, and a record of another boot is replaced
on its version, with the change of boot counted. A second writer that runs
at once for the host's number is named once for each change of boot, and
neither stops. Behind each attempt the writer rests one second, `PACE_US`,
which a `const` assertion holds below the floor of a zone's report period.
The writer is a value its caller runs on a thread of the caller's own: the
kernel crate starts no thread and reads no clock for it.

The source (`crates/kestrike/src/failover/store_reports.rs`) reads the
records through the exchange that the service's store client sends
through, at most 16 reads to a call, and answers by the contract of
`ReportSource::latest`. The service counts a failed read of a report
record under the word `reports`, apart from the store's.

The lab build. A build of the reconciler under the cfg `kestrike_lab`
installs that source, and every other build installs `NoReports`
(`installed` of `crates/kestrike-reconciler/src/run.rs`). A lab build's run
names itself a lab build on standard error ahead of its first line
(`LAB_LINE` there), and the run of every other build prints no such line.
The reconciler's crate names the cfg in that file alone; its manifest declares the name to
the compiler, and the closed-gates rule lists both
(`crates/kestrike/src/gates_closed_tests.rs`, clauses 3 and 4). So the
fence mark's confirmation, which by the entry of 2026-12-29 under
"Failover rollout" in `docs/DECISIONS.md` binds from the change that gives
the service a report source in the place of `NoReports`, binds for no
build that ships: a shipped service still chooses no candidate, and a
service of either build calls the loop's survey and no step.

The bound. An answer of the source is a seal that was its host's newest
no longer ago than one pace, one write's deadline and one write of
unknown outcome with its read: four seconds where each store request ends
within one second, as the DynamoDB class's does. The read adds nothing: it is strongly
consistent, and the tick dates a report by a clock reading taken ahead of
the source's call. The loop checks the bound by no clock. It holds by the
form of the road, in which no seal waits behind another: where the
writer's writes fail, the record keeps its version, the loop reads no
advance and the gap is counted; the commit behind such a run carries the
newest seal. `docs/agents/reconciler.md` states the terms with their
lines under "A tick that runs over", and step 4 of
`docs/runbooks/failover/RB-activation.md` takes the sum as a sixth term
beside its five.

Reason. The loop's evidence of a lost owner host needs the hosts' reports,
and the service installed a source that answers `Unreachable` for every
host. The store is the one medium both ends already reach, it answers
while a host is dead, and its conditional write orders one host's seals
without a clock.

Rejected:

- A check of the report's seal time against the service's wall clock, in
  the source or in the loop. It brings a second clock and an allowance for
  the difference of two hosts' clocks, against an even lateness that a
  road with no queue does not have.
- A key formed as text beside the source, with no variant of the store's
  key. The writer would stand outside the `Store` trait and the store's
  classes would not know the record.
- A constant of the kernel crate that the service branches on. It
  compiles the source into a shipped build.
- A pace of the report period's floor. It cuts the writes to a third and
  lengthens the bound by two seconds.

Limits. No program of this tree starts the writer: the supervisor's call
of it, with the host's number, its key and the table of a pair of hosts,
comes with a later change. No lane runs the reconciler crate's cases under
the lab cfg; the shipped half of the case that holds the install, and of
the case that reads a run's first line, runs in the workspace suite, and
the lab half of each was run by hand. No policy file and
no role is written: the guide states in words which rights a host's role
needs. No case runs the writer or the source against a table of the
store's production class; a case of `crates/kestrike-aws` holds that the
read of a report record asks for a strongly consistent read.
