# 2027-01-01. The hardware lane's judge credits a release only to the run whose word its directory holds

A run of a role of the hardware lane that reaches its first case draws
one word of its own, 32 hexadecimal digits from the kernel's random
source, by the crate's draw of a run's id (`Clock::invocation` of
`crates/kestrike-tools/src/kani/run.rs`). `Execution::invoke` of
`crates/kestrike-tools/src/hardware_run/role.rs` writes the word and a
line feed into a new file `invocation` of the run directory, where
`new_lane` makes the role's lane ahead of the preparation of that case,
and gives the
word to the role's observer; `new_lane` gives the lane's observer the
same word. A first case that the lane leaves unstarted, as one whose
mappings file is past the byte limit, therefore stands beside the file.
An observer that holds a word writes it into each event it
appends, as the member `invocation` (`Observer::invoked` and `appended`
of `crates/kestrike-tools/src/hardware_host/observer.rs`); a field of
that key in an append would take the word's place, and no caller of the
lane or of the fault controller gives one. A role that
ends before its lane is made, a refusal among them, writes no
word, and
each `end` event of a role that ends before it reaches its first case
holds none, as before; a write of the word that fails can leave the
file in part or whole; the fault controller's
observer is given none.

The word is drawn where the lane is made and not at the open of the run
directory. A release is a case, so a run that ends before reaching its
first case has no release for the judge to hold to a word: such a run
has no release, and a word there would only change what the
run leaves. Two
recorded rows hold what it leaves. The case
`hardware_lane_command::each_row_gives_the_frozen_script_s_streams_exit_and_files_through_the_launcher`
of `crates/kestrike-tools/tests/hardware_lane_command.rs` compares the
whole tree that the launcher's commands write with the tree recorded
from the lane's script, and two of its rows open a run directory and
end ahead of any case: a `run` of an admitted role on an unsupported
platform row, which is not credited, and a `sweep` of one provisioned
role on such a row, which is not credited either. With the word drawn
at the directory's open each of the two trees held one file more than
its record; drawn at the lane's start both hold the recorded tree, and
no recorded file changes.

The judge's reads of a run's files
(`crates/kestrike-tools/src/hardware_lane/judge/run_files.rs`) hold a
case that is a release by its declaration to three checks more. They
make the three within the case's own checks, once those leave no defect
of the case. A defect of the three is reported after every earlier check
of the receipt's files, the role's end among them, and so only where
none of those leaves a defect:

- Where one of the case's two transcripts prints both of its lines, it
  prints the selection's ahead of the release's. No order is read across
  the two transcripts.
- The file `invocation` of the receipt's own directory holds one line of
  text, and the start event the case records, the log's observation of
  each of the two names and the exit event the case records each hold
  that text as `invocation`.
- For each of the two names, the entry holds exactly one event of that
  name among the events the order judge reads, its `observed`, its
  `killed` and its `ready`; that event stands under `observed`, and it
  equals the log's observation of that name in every member, its
  `ordinal` among them.

A fourth check, reported last of a whole judgment and only where it
leaves no other reason, holds every entry of a role
that records a release: an event of one of the two names that an entry
offers the order judge, under its `observed`, its `killed` or its
`ready` and by its `name` or, where that is falsy, its `kind`, must
equal in every member an observation that the log holds for that
entry's own case and must hold the directory's word as `invocation`, so
that a chain which names one of the two is met in such a role only by
events that the run logged, whichever case offers them (`offered` of
`run_files.rs`, which reads no `conjunction` and asks nothing of an
event of another name).

This narrows the entry of 2026-12-25 in [the decisions](../DECISIONS.md)
that opens "The hardware lane's judge takes a release case's null end
digest only where": of the limits that entry states, a receipt of one
run that is given another run's start event, observations and exit event
is now refused for a release, and an observation of one of the two names
in another entry of a role that records a release is now held to the log.

Reason: three faults of the reads, each of which needed one file of a
run that was changed behind the run: the receipt for the first two, and
the standard error transcript alone for the third. The log's events and
the transcripts did not
have to come from one run: two runs of a role under one episode can each
print the two lines, and the receipt of the one that ran with no
observer, given the other's start event, observations and exit event,
was credited in its own directory, though no observer saw that run. The
order judge walks a chain of the profile's `conjunction` over the
receipt's own events by their ordinals, and the reads placed the log's
events by their lines, so a receipt whose two observations traded their
ordinals, or that held a further event of the release's name under
`ready`, met a chain that names the release first and the log's order at
once, which no one execution gave. And a transcript whose two lines
traded places was credited beside a log that the lane's relay, which
reads a stream in its order, could not have written from it.

The word is the run's and not the receipt's. The receipt holds no word
of its own apart from its copies of the events; the reads take it from a
file beside the receipt and compare it with four events of the log, the
start event and the exit event the case records and the observation of
each of the two names,
by equality. A receipt that was changed alone therefore names either the
events of its own run, which hold its directory's word, or the events of
another run, which hold another.

What a user of the lane reads differently:

- A release is credited only from a run of a lane that writes the word.
  A receipt of an earlier lane, whose events hold no `invocation` and
  whose directory holds no such file, earns no credit as a release.
  Where the receipt passes the earlier checks it is refused by the file
  its directory lacks; one whose `end` event holds no `last_exit`
  either is refused ahead of that, by the role's end, if reached and the
  link is its first defect. The release is
  run again. The committed
  manifest declares one release case, in a profile that reads pending on
  every platform row, so no receipt of record is credited as a release.
- Every event that a run appends from its first case on holds one member
  more, and the directory of a run that reached a case holds one file
  more. A run that ends ahead of the making of its lane leaves the files
  and the events it left before; one whose write of the word fails can
  leave that file in part or whole. No reader of an event holds a closed
  list of its members.
- A refusal by an earlier check of a receipt's files keeps its
  sentence: among the checks the reads make of one receipt's files a
  defect of the three is reported after the role's end. Only that
  order of report is kept. What
  a judgment checks behind the files of its receipts comes behind the
  three: a release whose exit event reads its host's clock ahead of its
  start event and whose directory holds no word of its run, which that
  later check refused, now reads the refusal of the file. A defect of
  the fourth check is a reason only where the judgment leaves no other,
  so it changes no sentence that stood.
- A case that is no release is judged as before, but for an event of
  one of the two names in a role that records a release, which the
  fourth check holds. NOT KEPT: the decision of 2027-01-02 in
  `2027-01-02-0640-the-judge-holds-every-recorded-event-to-the-log.md`
  holds the events of such a case to the log as well.

Not chosen: a word in the receipt, which a writer of the receipt sets; a
word derived from the run directory's identity, which a copy of the
directory to another host loses; a check of the word for every case:
a case that is no release turns no missing file into credit, and the
check would refuse every receipt of an earlier lane; and holding every
event the order judge reads to the log, which a landed case forbids for
a case that releases nothing. NOT KEPT: the decision of 2027-01-02 in
`2027-01-02-0640-the-judge-holds-every-recorded-event-to-the-log.md`
chooses it, and the landed case now requires the refusal.

Limits: a writer who changes the log and the word in the receipt's
directory consistently with the receipt can pass, and so can a
receipt laid beside all the files of another run and given that run's
events. Three roads by which an event of one of the two names still
meets a chain with no file behind it stay open, as on `main`: a role
that records no release, which the fourth check does not read, also
where a chain names it beside the release's role; the launch judgment;
and every other caller of the pass that reads no file of a run, each of
which takes the entry's word for a release and for a chain.
NOT KEPT: by the decision of 2027-01-02 in
`2027-01-02-0640-the-judge-holds-every-recorded-event-to-the-log.md`
the reads hold every entry's events to their own case's name and run,
whatever the role records, so the first of the three roads is closed
for a receipt whose files the judge reads.
The role's `end` event is held to the run by its `last_exit`, an
ordinal, and not by the word. No hardware case ran: the cases drive the
lane's own writer over a stand-in test executable.
