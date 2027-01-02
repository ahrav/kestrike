# 2027-01-02. The hardware lane's judge holds every event a receipt records to the observer's log, for a case that releases nothing as for a release

The judge's reads of a run's files
(`crates/kestrike-tools/src/hardware_lane/judge/run_files.rs`) hold each
event that a receipt copies from the observer's log to that log, whatever
its case declares:

- Each event of an entry that the order judge reads, an item of
  `observed`, the `killed` and the `ready`, is of the kind of its place
  and names the case, and stands in the log, equal in every member and
  with each number of the log's type, between the case's start event and
  its exit event.
- A kill is recorded only in a role for which the manifest declares
  `kill`. Where its run left a word, in the file `invocation` of the
  receipt's directory or in the member `invocation` of the case's start
  event, its kill or its exit event, each of the three events holds the
  word of that directory. The directory holds no such file only where the
  look at its name finds no entry: a look that fails otherwise is a defect
  of the kill.
- Where a receipt's own files leave no defect, the log beside it holds
  every event the receipt records, its acknowledgement, its start event
  and its exit event among them, each under an integer ordinal that no
  other recorded event holds, and holds them in the order of those
  ordinals.
- Where two receipts or more are judged, each log holds as well no
  acknowledgement of a recorded case and no `end` event of a judged role
  but the recorded one, and holds each judged role's `end` event behind
  the exit event that role's receipt records last.
- The exit event of a case that records a mappings digest holds the
  outcome of the lane's read behind the case; a member of the word's name
  that holds no text is no outcome, and the lane's word stands beside no
  digest of that read: neither the event's digest of both reads nor a
  digest that the entry records behind the case, whatever the entry
  records ahead of it.
- An event of the log that equals a recorded start event or exit event by
  value and spells a number otherwise is no copy of it, and it counts
  against the receipt as the copy does. The rule of a case's clock reads
  each such event against the other event the case records. The rules of
  a case's run in the log, on an `end` event or another start event of
  the case between its two events, on a start event behind its exit
  event and on the order of the recorded exit events, are asked a second
  time from the first line that holds each recorded event by value, and
  a release's observations stand ahead of that line of its exit event.

This replaces three statements of the entry of 2027-01-01 that opens "The
hardware lane's judge credits a release only to the run whose word its
directory holds". That entry keeps its words, and behind each of the three
statements it now holds one sentence that opens NOT KEPT and names this
file.

- "A case that is no release is judged as before, but for an event of
  one of the two names in a role that records a release, which the
  fourth check holds." Such a case is now held to the log as the list
  above states.
- Among the alternatives not chosen, "holding every event the order
  judge reads to the log, which a landed case forbids for a case that
  releases nothing". It is chosen. The case that forbade it,
  `a_case_that_releases_nothing_keeps_its_credit_over_a_log_with_no_observation`
  of `crates/kestrike-tools/tests/hardware_run/run_files.rs`, required
  credit over a log with no observation. It now stands there as
  `a_case_that_releases_nothing_earns_no_credit_over_a_log_with_no_observation`
  and requires the refusal.
- Among the limits, the first of the three roads that "stay open, as on
  `main`": "a role that records no release, which the fourth check does
  not read, also where a chain names it beside the release's role".
  Every entry's events are held to their own case's name and run,
  whatever the role records, so that road is closed for a receipt whose
  files the judge reads.

Two statements of that entry stand, and this decision adds to each:

- "among the checks the reads make of one receipt's files a defect of
  the three is reported after the role's end." The defects of the
  entry's events that the order judge reads stand behind the three, and
  that entry's fourth check behind every other reason of a judgment.
- "A run that ends ahead of the making of its lane leaves the files and
  the events it left before". A role whose lane is made and that ends
  ahead of its first case leaves one file more, the file `invocation`
  of its run's word, in its run directory; its `end` event holds no
  word. The case
  `an_oversized_mappings_file_ahead_of_a_case_leaves_the_case_unstarted_and_the_stand_in_not_run`
  of `crates/kestrike-tools/tests/hardware_run/mod.rs` holds that file's
  bytes at the first listing of such a run, whose first case names a
  mappings file past the format's limit.

Where a receipt records a release, what the first item of the list above
finds of an event that the order judge finds by one of the release's two
names is no defect of its entry. It is a reason of the whole judgment,
given only where no other stands and behind the sentence of that entry's
fourth check, which names such an event first; the check of the recorded
ordinals passes over such an event in a receipt that either of the two
refuses. So the fourth check's sentence and each refusal that stood
beside such an event keep their place, and no finding is lost: an event
of those names that the log holds as an observation of its case, with the
run's word, outside that case's run is refused by this decision's
sentence, last. Every other event, and every receipt that records no
release, is judged at its entry.

Reason: the pass orders a receipt's own copies of its events by their
ordinals, and matches an acknowledgement with a readiness, from the
receipt alone. While the reads held a release's two observations to the
log and no other event, a receipt credited with an observation that no
log held, with an event of another kind or case in a place of its entry,
with a kill of another run, with `true` for an ordinal, which the order
judge reads as 1, under a chain that its log's lines contradict, and
beside a peer's log that held no `end` event of its role. Each needed
one file of a run changed behind the run.

What a user of the lane reads differently:

- A receipt is credited only beside a log that holds every event it
  records. A log that lacks one of them, or holds two of them under one
  ordinal or in another order than their ordinals, earns no credit, and
  neither does a copy of the log that lacks a peer's `end` event.
- A recorded kill of a run that left a word is credited only with that
  word in the case's start event, its kill and its exit event.
- A receipt of a lane that wrote no outcome into its exit events, and
  that records a mappings digest, earns no credit.

Not chosen: refusing a kill whose run left no word, as a release with
no word is refused. The recorded receipts of a killed role that the
judge's cases replay are of a lane that wrote no word, and no member of
a receipt that the judge reads says which lane wrote it: the envelope's
version did not change with the word, and the members that a later lane
added to its events came ahead of it. Holding the `observe: ` lines of
a case that releases nothing to the log's observations, as a release's
two lines are held, is not part of this decision.

Limits: a writer who takes the word out of the directory and out of the
three events of a kill is judged as a lane that wrote none. A writer
who changes the log consistently with the receipt, and the word in the
receipt's directory with both, can pass. The launch judgment and every
other caller of the pass that reads no file of a run take the entry's
events as the receipt gives them. No hardware case ran: the cases drive
the lane's own writer over a stand-in test executable, or lay the files
of a recorded run.
