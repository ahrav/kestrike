# 2027-01-02. While a host's agent changes its build over report schema 12 under a running owner, a failed device command can get no ticket, two tickets or a silent rise, and no pair of builds that exist makes that change

Four rows of the alarm catalog read an owner's counts of failed device
commands in two forms
(`crates/kestrike/src/failover/report/alarms.json`). `read-failed` and
`write-failed` read the counts in 32 bits, `entries.read_failed` and
`entries.write_failed`. `read-failed-byte` and `write-failed-byte` read
the bytes `entries.read_errors` and `entries.write_errors` behind a guard
that sets aside every report of schema 13, 14, 15 or 16. A report of
schema 12 states the byte and no wide count. So the byte rows read the
reports of an agent whose build seals schema 12, and the wide rows the
wide counts that a later agent seals.

**The limit.** While the build of a host's agent changes over that
boundary under an owner that keeps running, from schema 12 to a later
schema or back, a failed device command of the owner's tenure can raise:

- no ticket, where it failed between the last report of one agent and
  the first report of the next. The next agent is a new writer boot. The
  row that reads its form holds no count of the tenure, and the count in
  a writer boot's first report is that row's baseline, which fires
  nothing. The row of the other form does not read that report.
- two tickets. Each row counts from what it read of the tenure in its
  own form, so the row of one form can ticket a failure that the row of
  the other form has ticketed.
- nothing, for a rise behind a latch that still stands. A byte row that
  fired stays latched until a report that it reads shows no rise. The
  guard keeps every report of schema 13 to 16 from it, so the latch
  stands through them, and the next rise on a report of schema 12
  follows the ticketed one and fires nothing.

These are readings of the rows and of the reference evaluator
(`rise`, `Rule::unseen` and `Rule::guarded` in
`crates/kestrike/src/failover/report/alarm_tests/mod.rs`). This decision
changes no row and no evaluator. It states the limit and does not close
it.

**Why no pair of builds that exist makes that change.** The limit needs
reports of both forms over one owner's counts. An entry holds the wide
count only where its owner writes link version 14 or later: the link
reads a status of version 13 under the entry of schema 12, the byte and
no wide count (`status_form` in `crates/kestrike/src/host/link.rs`). So
the owner has to write link version 14 or later, and the agent that
seals schema 12 has to read that version: a status of a version outside
the link's `READS` is refused, and the report holds no entry of its
process.

On the first-parent history of `main`, nineteen commits hold an agent
that seals schema 12 and reads link version 14, from
`d22a50472d1c9000d1e757eeea73f0f1b785d98b` to
`40c3207ddc536ee917a5680a4e455c82221250ec`. At each of them `SCHEMA` of
`crates/kestrike/src/failover/report.rs` reads 12, and `READS` of
`crates/kestrike/src/host/link.rs` reads `(10, 14)` beside a `VERSION`
of 13. The commit ahead of the first reads versions 10 to 13, and the
commit behind the last seals schema 13. At each of the nineteen, every
call of the agent's constructor `Agent::new` under `crates/` stands in a
test file: the same 27 calls in the same 17 files, which are
`failover/rollout_tests/sweep.rs`, `failover/zone_loop_tests/walk.rs`,
`net/takeover_history_tests/fleet/hosts.rs` and fourteen files of
`host/` whose names end in `_tests.rs`. So no build of any of the
nineteen constructs an agent, and none seals a host report.

For the tree as it stands, the entry of 2026-12-28 in
[the decision record](../DECISIONS.md#failover-rollout) that opens "The
pin of the reader's answers moves with the report's schema and the
link's version" says: "No build of this tree seals a report in
production". The same entry says: "`Writer::seal` has one caller outside
the test files, `Agent::seal` under `Agent::turn`
(`crates/kestrike/src/host/agent.rs`), and `Agent::new` has one in the
workspace, `supervised_agent` (`crates/kestrike/src/bind/mod.rs`),
compiled for tests and under the lab cfg alone."

**What ends this ground.** Each of these brings the limit back for a
decision of its own:

- a change that constructs an agent outside the test and lab builds, or
  that ships a build which seals a host report;
- a record of a lab, a rehearsal or a deployment that names an agent
  artifact which seals schema 12 beside an owner that writes link
  version 14;
- a writer that can seal another schema than its build's `SCHEMA`.

**The gap that stays open beside it.** A known byte count in a report
of schema 13, 14, 15 or 16 that states no wide count raises no ticket.
An owner that writes link version 13 states the byte alone. An agent of
this build seals its entry into a report of schema 16 with the byte and
a wide count of null. The byte rows set that report aside and the wide
rows read null, so no row reads the count. The case
`a_known_byte_count_under_a_report_of_schema_16_raises_no_ticket` in
`crates/kestrike/src/failover/report/alarm_tests/device_rows.rs` shows
it: the byte counts of failed reads and of failed writes each rise by
one across two such reports and none of the four rows fires, and the
same two reports fire each byte row once where their schema reads 12.
No row is changed for it here, and the sentences of the guide stand
until a change keeps them.
`docs/runbooks/failover/RB-route-device.md` says in the rows
`read-failed-byte`, `write-failed-byte` and `write-failed`, by a mark
behind the sentence, and for the row `read-failed` by a mark in step G1,
where its promise that one of the two forms is read is not kept. The row
`read-failed` takes no mark of its own, since it holds a figure of an
older sentence and the check of figures frees a row of a table only
whole.

**What this tree's rows do in two histories.** Each is stated as what
is, and neither as a promise:

- An owner on link version 13 is kept through a change of its agent
  from one that seals schema 12 to one that seals schema 16, and its
  byte count rises once. The byte row of that command fires once, at
  the old agent's last report. The wide row does not fire.
- At the byte's ceiling, a report that reads the byte 254 and no wide
  count arrives first, a report of an earlier writer boot that reads 253
  in both forms arrives behind it, and a report of a third boot reads
  300 in the wide count. The wide row fires at the third, on the rise
  above the late report's count. Where the first report is of schema
  12, the byte row fires on it as well, and the operator holds two
  tickets. Where it is of schema 16, no row fires on it.

Reason: the guide says of every report of schema 13 to 16 that it states
the wide count, which holds only of an owner that writes link version 14
or later, and the limit stood in no file of the tree. No build that
seals schema 12 beside such an owner exists, so a row for that change
would be code that nothing runs.

Not shown: no build of the nineteen commits was made or run. The
constants were read at each of the nineteen and at the two commits
beside them, and the constructor's callers by a search of `crates/` at
each of the nineteen that left two directories of the SPDK device's
hardware tests unread; the callers of `Writer::seal` were read at the
first and the last of them alone. No owner that writes link version 13
ran: the case frames its status from this build's encoding, with the
entry in the schema-12 form. The case runs one agent boot and no change
of an agent's build. The two histories were run once, over fixture
reports, on an earlier commit of `main` whose rows, evaluator and
report codec are the files of this tree; no committed case runs them.
