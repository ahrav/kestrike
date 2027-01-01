# 2026-12-31. The host agent keeps an ended tenure's store alarm for the first report with room for it, and the alarm gives way to each entry with a reading

**An accepted status can state a store alarm of its tenure that no report
carries, and the agent then keeps the alarm for one later report**
(STORE-ALARM-YIELDS in `crates/kestrike/src/host/agent.rs`). The alarm is
the store client's mark, where it is neither unavailable nor clear, and
otherwise the withdrawal `regression`. The agent keeps it once a status of
another tenure or incarnation takes the volume's row for the same shard.
Reason: such a tenure states its alarm in its last statuses alone, the next
start's first status can take the row about a second later, and under the
zone loop's default timers a report falls due each 10 s or more seldom. So
the rows `store-regression`, `withdrawn-regression` and
`store-instance-change` could page nobody.

**The kept alarm takes no report away from an entry with a reading.** A
report carries one entry a volume. The agent first chooses a report's
entries as if it kept no alarm. The alarm then goes where the report holds
no entry of its volume and is under its entry cap, or where that entry says
a phase and an exit label alone, as the entry of a start that began again
short of service does. No alarm row reads such an entry, and the next report
repeats it while the start still does. Reason: each other entry can be the
one report of a count, of a planned exit, of a start's final status or of a
reading that a row takes from one report, and the absence of an entry can be
what ends a row's run.

So the alarm can stand in the next report where the successor's start has
reached no entry by that seal. Behind a successor that serves at each seal
it waits, and it can wait without end. No figure says how often that
happens.

**It waits one report more behind a report that held a store alarm of the
volume.** A row reads a condition that holds in two reports in a row as one
event, so the second of two endings that the same row reads would page
nobody.

**Its entry names the ended tenure, its serving state, the mark and, where
there was one, a withdrawal for a regression, in phase `withdrawn`, and no
other reading.** A row or the zone loop would take a reading for the
volume's present state. The producer-missing gauge counts the report without
the entry, and the zone loop passes over it where it joins an owner's entry
by the shard record's tenure (`VolumeEntry::kept_alarm`).

**An alarm is carried once.** The agent compares the volume, the shard, the
tenure and the mark. A mark behind a regression that a report carried is
another alarm, since another row reads it. A regression behind a mark is
none, since beside a mark the rows read the mark alone. A volume keeps one
alarm, the latest, and it does not expire.

**A kept parked status is read by the tenure of its entry.** A parked status
names no tenure and keeps the entry of the tenure that ended. The agent
compares the reports' entries with the entry's tenure, so one report ends
the wait of such a status, and the row of a parked status takes over what a
report carried of the same incarnation's tenure. And a last or a final
status that does not encode leaves an earlier kept one of its volume in its
place. Where such a status states a store alarm, the agent keeps the alarm
all the same, since the alarm's own entry encodes.

Why the wait has no bound: tenure A ends for the store, and its successor B
serves, with a fresh status at each seal. A report that carries A leaves out
B's entry of that seal. To lose nothing, the next report would carry it in
place of B's entry of its own seal, and so on, so each later report would
state a past reading of an owner that serves now. One entry a volume
therefore cannot give a bound, each other entry, and present readings at
once. A bound that keeps the other two needs a second entry of a volume in a
report, which is a change of the report's contract.

What changes for others: the release gate can halt a wave on a kept alarm
with a withdrawal, where the host's report is fresh and its build is the
target's, since it halts on each withdrawal but a planned one.

Limits: an agent that restarts forgets what it kept, the erase of a volume's
store takes its kept alarm, and a later store alarm of the volume replaces a
kept one. A volume that gives no later status leaves its last status to the
3 s in which it is fresh. An entry has one member for the withdrawal, so a
regression behind an earlier cause with a clear mark stays unseen. A tenure
that the store ends ahead of serving can end with no status that says so,
and the agent then has nothing to keep. Where the report behind a kept alarm
holds another ending that the same row reads, the two make one page.
