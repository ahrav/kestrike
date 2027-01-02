//! The files a role's run leaves beside its receipt, to which [`defect`] holds the receipt ahead of a
//! credit: the two transcripts of each recorded case, the case's exit event in the observer's log
//! of the receipt's episode, the role's `end` event in that log and, for a case that is a release
//! by its declaration, its start event
//! and its two observations of the released record in that log, the two lines of those
//! observations in its own transcripts, and the word of its run, which the lane writes into the
//! receipt's directory and into each of those events.
//!
//! The lane makes a role's run directory under its artifacts directory, directly under it where the
//! directory's name, which the lane makes of the run's id, the attempt, the profile and the role,
//! holds no path separator, and writes the receipt and each case's transcripts there. A sweep
//! hands every role one artifacts directory and, where none is named, the observer directory
//! `observer` under it. The log of a receipt's episode is then `observer/<episode>.jsonl` in the
//! directory that holds the receipt's own directory. Every read starts from the receipt's file: the
//! judge resolves each receipt's path once, behind every link, ahead of the read of its bytes, and
//! the receipt's own directory is the directory that holds that file. The section's `artifacts` is
//! relative to the role's working directory, which a judge started elsewhere does not share, and is
//! not read.
//!
//! The reads hold a receipt to what stands at those places and, beyond its own record, to the exit
//! events that the other receipts of its judgment whose own files leave no defect record, which
//! the log at its place must hold as well. A receipt of a
//! role that ran with no observer directory, or with one named elsewhere, or whose run directory
//! stands deeper than directly under the artifacts directory, as a run id, a profile or a role whose
//! name holds a separator puts it, has no exit event at that place; a receipt whose file stands in
//! a directory that lacks a transcript's name has no transcript beside it: each has a defect. A
//! link to a receipt is held to the files beside the receipt it names, not to those beside the
//! link. The reads do not show that the transcripts they find came from the receipt's run, so a
//! receipt copied beside another run's files is held to those, and they hold the log to the
//! receipt's own record of its exit event: the caller trusts both directories. For a release
//! the reads also hold the log's events to the word of the run that the receipt's own directory
//! states, as the paragraphs on a release say; that word is one of the files beside the receipt.
//!
//! Every exit event of a case under the receipt's episode, profile and role must carry the case's
//! `exit`: a role started twice under one episode, which a sweep refuses and the lane's `run` does
//! not, leaves both runs' events in the log, and each run's receipt has a defect where the other
//! run ended the case with another status, while a second event of the same status keeps the
//! credit of a receipt judged alone; among two receipts or more whose own files leave no defect
//! such an event is another attempt of the case, which the last paragraph refuses, only where it
//! does not equal the event the receipt records: an equal repeat keeps the
//! credit there too. The log must also hold the event the
//! receipt's case records under `end`, so an exit
//! event of another run of the role does not stand for the receipt's own: a receipt whose `end` is
//! null, as a role with no observer directory writes it, has a defect beside any log. The reads
//! hold a receipt's exit events to the log and its transcripts to the receipt.
//!
//! The exit event also holds what the lane said of its read of the mappings file behind the case.
//! Where that read gave no digest behind a reading ahead of the case, the lane writes one word,
//! `mappings_unread`, into the case's entry and into the exit event it appends behind the read,
//! and the pass takes a release's null end digest only under the word `absent`. The entry's word
//! is the receipt's own, so the reads hold it to the event's: a case whose entry holds another
//! `mappings_unread` than its exit event, or one where the event holds none, or none where the
//! event holds one, has a defect. A receipt whose word alone was changed is refused so, and so is
//! one whose end digest was set with the word taken out, and one whose `end` was changed to
//! match, which the log does not hold. An entry and an event of a lane that wrote no such member
//! hold none and pass this read. A writer who changes the log as well as the receipt is not
//! refused, and the callers of the pass that read no file of a run take the entry's word.
//!
//! The exit event holds the other half of that read as well. The entry's two digests,
//! `mappings.sha256` ahead of the case and `mappings_after` behind it, are both the receipt's
//! own, and the pass takes them where they are equal. So where the lane's read behind the case
//! gives another digest than its read ahead of it, the lane writes that second digest into the
//! exit event as `mappings_changed`, and a case whose exit event holds the member has a defect,
//! whatever its entry records: a receipt whose `mappings_after` alone was set back to the first
//! digest is refused so, and so is one whose `mappings.sha256` was set to the second. Where the
//! two reads give one digest, the lane writes it into the exit event as `mappings_unchanged`,
//! and a case whose entry records another digest ahead of the case or behind it than that
//! member has a defect: a receipt whose two digests of a case were both set to another digest,
//! as the digest of an earlier case of the role, is refused so. An event
//! of a lane that wrote no such member holds none, so its absence there does not show that the
//! two reads gave one digest: a case whose entry records a digest ahead of the case, and whose
//! exit event holds none of the lane's three members for its read behind the case,
//! `mappings_unchanged`, `mappings_changed` and `mappings_unread`, has a defect, since the
//! equality of the entry's two digests would be the receipt's own word. The lane's word is a
//! text, so a member of its name that holds no text is none of the three; and a read that
//! gave no digest leaves none behind the case, so an exit event that holds the word beside
//! its digest of both reads, or beside an entry that records a digest behind the case, has a
//! defect as well, whatever the entry records ahead of the case. A writer who changes
//! the log as well as the receipt is not
//! refused; and the callers of the pass that read no file of a run take the entry's digests.
//!
//! The reads hold the role to its end as well. Where the lane's `finish` appends a role's `end`
//! event, the event stands behind every case the role ran and behind the attempt of `finish`
//! to write the receipt, and holds the code `finish` decided as `status`: 0 for a role it
//! credits, and another status otherwise, as for a signal that its one check at the role's end
//! sees and that left nothing in a case's entry. `finish` writes into that event, as
//! `last_exit`, the `ordinal` of the exit event that the receipt's last case records, where it
//! records one, which its observer gave that event under the log's
//! lock: the event names the run it ends. So the first event of kind `end` of the receipt's
//! episode, profile and role
//! that stands behind the exit event its last recorded case records must name that exit event,
//! its `last_exit` and the exit event's `ordinal` in the log both integers of one value, and
//! must hold the integer 0 as
//! its `status`, and no start event of the role may stand between the two: a run that left no
//! `end` event is not credited by the event of a later run of the role under the same episode.
//! The exit events the receipt records must stand in the log in the receipt's order, with no
//! `end` event of the role between two of them: one run's `end` event does not credit a receipt
//! that names exit events of two runs of the role. Nor may a start event of the role stand
//! between two of them that names another case than the second's and equals no start event the
//! receipt records and the log holds: a run of the role starts with its first case, so where
//! the earlier of two runs left no `end` event, the later run's first start event tells the two
//! apart. Nor may a start event of the second's case stand there that does not equal the start
//! event that case records, where the log holds the recorded one: one run appends one start
//! event of a case, so a later run that began with the second case is told by its own start
//! event where the earlier run left one of that case. Nor may the start event a case records,
//! where the log holds it, stand ahead of the exit event of the case the receipt records before
//! it: one run of a role runs its cases one behind the other, so two recorded cases that
//! overlap in the log are of no one run. No event names a manifest, so where the
//! earlier run ended ahead of that case's start the two runs are not told apart. Where the
//! log holds the start event a case
//! records, that event must stand ahead of the exit event the case records, and no `end` event
//! of the role and no other start event of the case may stand between the two: a receipt that
//! keeps its own start event and names the exit event of another run of the role, a later one
//! or an earlier one, is not credited by that run's `end` event. The place in the log decides,
//! and no clock reading. An event that a receipt records is the log's event only where it
//! equals it in every member and spells each number as the log does, an integer for an
//! integer: the lane writes its copies from the values it appends, so a reading spelled as an
//! equal float, or a `false` for a 0, is no copy, and a case's `exit` is held to the `status`
//! of its exit event in the same way. A
//! start event that equals the recorded one is no other. The log must hold the start event a
//! case records among its start events of the case: where none of them equals it, a null or an
//! absent `start` included, the case has a defect. The lane appends a case's start event ahead
//! of the case and records it, so start events of which none is the recorded one are
//! another run's, a receipt whose start event was changed or taken out is not credited by
//! the exit event of another run of the role, and an exit event whose start event stands in
//! no log is of no run that the log shows. An event of the log that equals a recorded start
//! event or exit event by value and spells a number otherwise is no copy, and it still bounds
//! the case: the rules of this paragraph on a case's start event and its exit event, and on
//! what stands between two recorded exit events, are asked a second time with each recorded
//! event at the first line that holds an event equal to it by value, and with a start event
//! taken for the recorded one where it equals it by value. So a start event so spelled with
//! an `end` event of the role or another start event of the case behind it, ahead of the
//! recorded exit event, refuses the case, and so does an exit event so spelled that stands
//! ahead of the case's start event. The rule of the case recorded before is not asked that
//! second time, and two spellings of one event with none of these between them are no
//! defect. An `end` event counts
//! only on a line that a
//! line feed ends, so an append that failed within its line leaves none; a lone carriage return
//! ends a line of the log, as it does for every other event, and completes no `end` event. Each
//! receipt's role is
//! held to the `end` event in its own log, the first behind its last recorded exit event; where
//! two receipts or more are judged, every `end` event that a log of the judgment holds of a
//! judged role is held to that event, a peer's copy of it among them, as the last paragraph
//! states. The
//! receipt's `credited` and `first_failure` are its writer's word, and this event is the lane's:
//! the reads credit no role whose `end` event the lane appended with another status than 0, or
//! not at all, where the role's run alone appends to the log from its first recorded exit event
//! to its `end` event.
//! The lane's `finish` appends no `end` event of the status 0 for a role whose code it decided
//! otherwise: it decides the
//! role's code ahead of its write of the receipt and appends the event behind that write, with
//! the code the write left. An append that fails with no line under the code 0 sets that code
//! to 2 and leaves no event. On each path
//! the custody status 4 and the status 1 of a failed write of the
//! role's output still decide how the role's process exits, so the two can
//! follow an `end` event of 0. An `end` event that holds no `last_exit`, as a lane that wrote
//! no such member leaves it and as the event of a role that the lane refused ahead of its first
//! start, names no exit event: the reads credit no `end` event by its place alone, so the
//! receipt of such a lane's whole run earns no credit. A log cut ahead of the role's `end` event
//! takes the credit of
//! a whole run. Where another run of the role under the same episode appends at the same time,
//! its start event between a whole run's last exit
//! event and its `end` event, or its `end` event that stands first there, where its
//! `last_exit` is absent or another
//! integer than that exit event's ordinal or its status is not 0, or its `end` event between
//! two of the whole run's exit events, or
//! its start event there, or
//! its `end` event or its start event of a case between that case's start event and its exit
//! event in the whole run,
//! takes the whole run's credit; its `end` event behind the last exit event
//! of a run that ended otherwise, or left no `end` event, credits that run only where its
//! `last_exit` is the integer ordinal of that exit event and its status is 0. The observer
//! numbers an
//! event one past the log's nonblank lines under the log's lock unless the caller's fields
//! name an `ordinal`, the lane's appends name none, and the reads check a log's ordinals for
//! two things. Under the ordinal of the role's last recorded exit event the log may hold no
//! other exit event of the role that does not equal it, since the link of the `end` event
//! behind the two would name both. And each event a receipt records holds an integer ordinal
//! that no other recorded event holds, and the log holds the recorded events in the order of
//! those ordinals, as the last paragraph states. A receipt that is
//! given every event of another run as its own is not told from that run's, but for a release
//! among its cases, whose events must carry the word of the run in the receipt's own directory.
//!
//! They hold three more events to the log for one kind of case: a case that is a release by its
//! declaration, by [`releases`], one that names `KESTRIKE_RELEASE_STATE_DIR` and no
//! `KESTRIKE_MAPPINGS`. A release is the one place where events of a
//! receipt turn a file the lane did not find into credit, and the pass reads those events from the
//! receipt's own copy. The reads hold such a case whatever `mappings_after` its entry records: the
//! pass takes an end digest equal to the recorded one, where no `mappings_unread` stands beside it,
//! as well as the null of a release, and each is the receipt's own word. A receipt whose null
//! was changed to the recorded digest, with the word beside the null taken out, passes the pass
//! and is refused ahead of these reads, by the comparison with the word of its exit event, where
//! the log holds that word. A release reaches these reads with an end digest where neither its
//! entry nor its exit event holds a word: one whose read behind the case found the recorded
//! digest, as a record put back behind the release leaves it, and one of a lane that wrote no
//! such member. So the log must hold, among its events of kind `observed` for the receipt's
//! episode, profile and role and for the case, exactly one of each name of [`RELEASED_RECORDS`],
//! with the recorded `mappings.sha256` as its `detail`, and the two must stand within the case's
//! own execution: behind the start event the case records under `start`, which the log must hold
//! among its events of kind `start` for the case, the selection ahead of the release, and both
//! ahead of the exit event the case records under `end` and of every exit event of the case
//! that equals it by value. The lane appends a case's start event
//! ahead of the case and its exit event behind it, so the observations of another run of the role
//! under the same episode stand outside the two and earn this run's receipt no credit. The order
//! is the order of the log's lines: the lane's observer appends each event behind the log's last
//! byte under an exclusive lock, so an event stands ahead of every event appended after it. The
//! pass and the order judge read the two observations from the receipt's own copies. The order
//! judge walks a chain of the profile's `conjunction`, which may name the two in either order,
//! over the events of an entry by their ordinals: its `observed` and, where each is truthy, its
//! `killed` and its `ready`, each found by its `name` or, where that is falsy, by its `kind`. So
//! the reads hold those copies to the log: for each of the two names, exactly one event of the
//! release's own entry among those three may hold that name so, it must stand under `observed`,
//! and it must equal the log's event of that name in every member, its `ordinal` among them. A
//! receipt whose two copies were given other ordinals, or whose entry was given a further event
//! of one of the names under `ready` or `killed`, so that a chain is met in an order the log's
//! lines do not hold, is refused: no one execution gave the two events both orders. An event
//! of one of the two names in another case's entry of the same role, which the order judge
//! reads as well, is held, as every event of an entry is, to that case's name and to the log
//! within that case's run, and is refused as well where it does not equal, in every member, an
//! observation that the log holds for that entry's own case, or does not hold the word of the
//! run, which the paragraph after the next states: a chain that names one of the two is then
//! met in such a role only by events that the run logged, whichever case offers them. In a
//! receipt that records a release, both findings about an event of one of the two names are
//! reasons of the whole judgment, given only where it leaves no other: the second rule's
//! first, and the finding of the entry's own reads where that rule leaves none. That
//! second rule does not read a role that records no release, whose entries are held to the
//! log as every entry is and to no word. What the reads leave open, the callers of the pass
//! that read no file of a run, stands under Limits in
//! `docs/decisions/2027-01-01-0059-a-release-is-credited-to-its-own-run.md`. A role started
//! twice under
//! one episode leaves both runs' observations in the
//! log: where one of the two names then stands there twice for the case, neither run's receipt
//! keeps the credit of its release. Two runs of a role that append to one log at the same time
//! can each leave events between the other's start and its exit: the place of a line does not
//! show which run wrote it, and the word of the run does, as the paragraph after the next
//! states.
//!
//! The start and the exit that bound the two observations in the log are the receipt's own word
//! for its execution: a receipt given another run's `start`, or its `start` and its `end`, names
//! that run's lines. So a release is also held to the case's own transcripts, which stand in the
//! receipt's own directory: for each name of [`RELEASED_RECORDS`] they must print exactly one line
//! `observe: <name> <detail>` whose detail is the recorded `mappings.sha256`. The lane relays each
//! such line of the two transcripts into the log, and the reads repeat the relay's reading of a
//! line here, by [`observation`], since the relay's module is built on Linux alone. A run that
//! printed no such line earns no credit by another run's events in the log. The relay reads one
//! stream in its order, so where both lines stand in one of the two transcripts the selection's
//! must stand ahead of the release's there: a transcript that prints the release first is not
//! one the log was relayed from. The reads infer no order across the two streams.
//!
//! The transcripts show that the files beside the receipt hold the two lines. Which run wrote
//! those files, and whether the events the receipt names are of the receipt's run, they leave
//! open: two runs of a role under one episode can each print the
//! two lines on one record, and the receipt of one that ran with no observer, given the other
//! run's start event, its two observations and its exit event, names a whole interval of the log
//! beside transcripts that print what that interval holds. So the lane gives each run of a role
//! one word of its own, 32 hexadecimal digits that it draws from the kernel's random source
//! ahead of the role's first case, and writes it in two places: as the one line of the file
//! [`INVOCATION`] in the run's directory, which it creates new there, and as the member
//! `invocation` of each event the run appends to the log from then on. The lane draws the word
//! where it makes the role's lane and not at the open of the run's directory: a role that ends
//! ahead of its first case has no word, and it has no release either, since it records no case
//! for the reads to credit. The
//! reads
//! take the word from that file of the receipt's own directory, which must open as a regular
//! file and hold a word in the one form that [`run_word`] states. The start
//! event the case records, the log's two observations and the exit event the case records must
//! each hold that word as the text of their `invocation`. The receipt states no word of its own:
//! its `start` and its `end` select events of the log by equality in every member, and the word
//! of an event so selected is the one the log holds. So a receipt that was changed alone names
//! either the events of its own run, which hold its directory's word, or events of another run,
//! which hold another. A release whose directory holds no such file, or whose events hold no
//! such member, as a lane that wrote no word leaves both, is not credited. A writer who changes
//! the log and the word in the receipt's directory consistently with the receipt can pass, and
//! so can a receipt laid beside all the files of another run, that run's word among them,
//! and given that run's events: the caller trusts both directories that far. The reads report
//! a defect of three checks of a release after the role's end, and make the three within
//! the case's own checks: the order of the two lines within one
//! transcript, the word, and the entry's events of the two names. So a receipt that an
//! earlier read refuses is refused by that read's sentence, and behind the three stand the
//! defects of the events of the release's entry that the order judge reads: a kill in a role
//! that declares none, an event of another kind or case than its place, an event that the
//! log does not hold within the case's run, and a kill that does not hold the run's word.
//! They hold the events of the two names in every entry of the role to the log's
//! observations of that entry's case and to the word as well, and report a defect of that
//! last of a whole judgment, only where it leaves no other reason; what the reads of an
//! entry's own events find of an event of the two names in such a receipt stands there too,
//! behind it, and not among the defects of the entry. Of
//! the recorded
//! `mappings.sha256`, which
//! no file of a run that unlinked its record states apart from the two observations, one change
//! in the receipt alone is
//! not refused: a change to the digest that the log and the transcripts already hold.
//!
//! The other events a receipt copies from the log, the start of a case that is no release, its
//! readiness, an acknowledgement, a kill and every other observation, are judged from the
//! receipt's own values by the pass, which orders them by their ordinals: the order judge walks
//! each chain of the profile's `conjunction` over the events of the entries, and matches each
//! acknowledgement with a readiness. The reads hold those copies to the log in two steps. Each
//! event of an entry that the order judge reads, each item of its `observed` and its `killed`
//! and its `ready` where each is truthy, must be of the kind of its place and name the case
//! as its `case`, and must stand in the log, equal in every member, ahead of
//! the case's exit event and, where the log holds the case's start event, behind it: the lane
//! appends each of them within the case's run and writes it whole into the entry, so an
//! observation that the log lacks earns no credit by the receipt's copy, and neither does an
//! event of another kind or another case in its place; the pass holds a
//! recorded kill to the `id` of the declared case, and the reads refuse one in a role for
//! which the manifest declares no `kill`. A recorded kill is held to the word of its run as
//! well, where the run left one: where the receipt's directory holds an entry at the name
//! [`INVOCATION`], or the case's start event, its kill or its exit event holds the member,
//! the file must hold a word and each of the three events that word. A kill with no word in
//! any of the four places is of a lane that wrote none and is judged without one, so a writer
//! who takes the word out of all four places is judged as such a lane. The directory holds no
//! entry at that name only where the look at it, which follows no link there, finds none: a
//! look that fails otherwise is a defect of the kill, which names the path and the error.
//! And where the files of
//! a receipt leave no
//! defect, the log beside it must hold every event that it records, its acknowledgement and its
//! start event among them, each with an integer ordinal that no other recorded event holds,
//! and hold those events in the order of their ordinals, as the last
//! paragraph states for one receipt and for more: the observer numbers an event as it appends
//! it, so an order of two recorded events that the log's lines do not hold is no order that a
//! run left. The
//! start event a case records has a rule of its own: it must be one of the log's start events of the case,
//! it bounds the case's run, as the paragraph
//! on the role's end states, and among two receipts or more whose own files leave no defect
//! every start event the log holds for the case must equal it, by the last paragraph.
//!
//! Each transcript is read within the judge's budget of a transcript and decoded as the lane's
//! writer decodes it. The `test result:`
//! lines the two streams print must be the case's recorded `summary`, and each witness the
//! manifest declares for the case must stand in them as often as the case's `witness_counts`
//! records, so a transcript that says otherwise than its receipt has a defect. The
//! writer's count of a witness is repeated here, since the writer's module is built on Linux alone.
//! The case's `closed` is held to that text as well, by the writer's rule: the `closing` line of
//! the role where the text holds it, and null otherwise. The pass refuses a truthy `closed`,
//! which is the receipt's own word, so a receipt whose `closed` was set to null beside
//! transcripts that print the line is refused here.
//!
//! A case whose entry records a kill is held to the look the lane makes ahead of a kill. The
//! lane reads the case's two transcripts once, on the turn the kill point falls due, for a
//! custody notice, a line of either that ends with the words of [`NOTICE_END`], and withholds
//! the kill where it finds one: SIGKILL would free the memory that a parked case keeps. The
//! receipt of a kill states no such look, so the reads repeat it over the transcripts beside
//! the receipt, each stream apart and split by [`Text::splitlines`], and a recorded kill whose
//! case's transcripts hold such a line has a defect. The transcripts hold no clock and no
//! place against the kill's event, so the reads do not tell a notice that stood at the lane's
//! look from one written between that look and the end of the case's process: every line of a
//! killed case's transcripts was written before that end, so either says that the case had
//! parked, or was parking, when the kill reached it, and the reads are stricter than the lane
//! by that window. A notice that the case's stream refused is in no file, and a park that
//! writes no notice is not read, as the lane reads neither.
//!
//! The judge reads no file of a run past a budget of bytes: [`RECEIPT_BYTES`] of a receipt,
//! [`LOG_BYTES`] of the observer's log and [`TRANSCRIPT_BYTES`] of a transcript. A longer file
//! is a defect in words of its own, and no part of it is judged. The three are the numbers of
//! the lane's and the fault controller's reads of the same files, which stand in
//! `hardware_host/facts.rs` with their ground; that module is built on Linux alone and this one
//! on every target, so this one holds the numbers again, and a case on Linux holds each to the
//! host module's.
//!
//! Each receipt reads its log by itself, within the budget of a log, and the judgment keeps the
//! events of that read for each receipt whose own files leave no defect. The joined text of a
//! case's two transcripts is cut into all its lines at once. The reads open the two transcripts
//! of a case, by [`TRANSCRIPTS`]; the pass reads a case's `listed` and `ignored` from the
//! receipt's entry.
//!
//! Each recorded case claims its pair of transcripts once for a whole judgment, by the identity of
//! the receipt's directory and the case's stem, and a second case or receipt that names the same
//! pair has a defect: two receipts laid in one directory whose cases share a stem are not both
//! credited by one pair. A pair copied beside a receipt that stands alone in its directory is
//! still credited where it prints what the receipt records. Each open follows links. The log is
//! read with no lock, behind the run: a judge started while a role still appends can read a part of
//! a line, which is a log that cannot be read.
//!
//! The receipts of one judgment are held to one run by the same exit events. The roles of one run
//! append to one log, and their receipts can stand under one artifacts directory, as one sweep
//! lays them, or under more, each beside a log that holds the run's events, as roles that ran on
//! two hosts can be handed over. The reads therefore compare no directory and no log's identity.
//! Where the own files of two receipts or more of a judgment leave no defect,
//! [`Judgment::apart`] gives a reason for each of those receipts that fails one of seven checks,
//! and one such receipt alone is held to two of them and to no other: the second, the order of
//! a case's own two events on its host's clock, and the last, the order of the events it
//! records in its log. Each exit event it records
//! must hold a host and a reading of the monotonic clock, which the lane's observer writes into
//! every event: the events of two runs of the same course can differ in their clock readings
//! alone, `monotonic_ns` and the diagnostic wall reading `wall_diagnostic`, and the check rests
//! on no wall reading, which can step back. No exit event it records may read its host's clock
//! ahead of the start event its case records, where that event holds a host and a reading too
//! and names the same host: the lane appends a case's start event ahead of its exit event, and
//! the check compares the two readings of one case and no two roles' clocks. It reads the
//! receipt's copy of each of the two events against every event of the log that equals the
//! other by value: the log holds each copy with each number of the copy's type, so the
//! receipt's own two are among them, and an exit event or a start event of the log that
//! equals a copy and spells a reading otherwise counts against the receipt as the copy does.
//! The
//! log it is held to must hold the exit event of every recorded case of every such receipt, equal
//! in every member, and not of its own receipt alone. And that log must hold no other exit event
//! of the episode, profile, role and case of a recorded one that does not equal it, as another
//! attempt of the case leaves one, and no start event of such a case that does not equal the
//! start event the case records, as an attempt that was cut ahead of its exit event leaves its
//! start event alone. Nor may it hold an acknowledgement of such a case that does not equal the
//! one the case records under `ack`, or any where it records none: a role that follows another
//! acknowledges a readiness once ahead of its case, so a role that ended behind its
//! acknowledgement and ahead of its start, and whose replacement then ran whole, is told by the
//! acknowledgement it left. Nor may it hold an `end` event of the episode, profile and role of such
//! a receipt that does not equal the `end` event that receipt's role is held to in its own
//! log: one attempt of a role appends at most one `end`
//! event, so an
//! attempt that the lane refused ahead of its first start, which leaves no start and no exit
//! event, is told by its `end` event where it left one, and a peer's log whose copy of a
//! judged role's `end` event holds another status than the role's own log is refused. It must
//! hold that `end` event itself, behind the first line that holds the exit event the role's
//! receipt records last: a log that lacks a judged role's `end` event, or holds it ahead of
//! that exit event alone, is refused. And that
//! log must hold every other event that a recorded case of such a receipt holds, its
//! acknowledgement, its start event and each event that the order judge reads, each with an
//! integer ordinal that no other recorded event holds, and must hold
//! the recorded events in the order of their ordinals: a receipt judged alone is held to that
//! over its own events. A
//! receipt whose own files leave a defect
//! takes no part.
//! Receipts under one directory read one log, which holds each one's own exit events by the reads
//! above, so a set under one directory is judged by those reads alone where each recorded exit
//! event holds its host and its clock reading and reads no clock ahead of its case's start
//! event, and that log holds one attempt and does not change
//! between the reads; a receipt alone is judged by them and by the order of each case's two
//! recorded events on one host's clock. An owner's
//! receipt of one run and a client's of another, each whole beside its own run's log under one
//! episode name, are not credited together: each log holds the other role's exit event of its own
//! run, at another reading of the clock, and not the event the other receipt records. A rerun
//! under the first run's episode whose roles append to the first run's log is not told apart
//! where the other attempt left no start and no exit event of a judged role and case, no
//! acknowledgement of such a case and no
//! `end` event of a judged role, as an attempt that was killed ahead of its first start leaves
//! none; a whole
//! pair whose log holds an exit event, a start event or an acknowledgement of such a case
//! that does not equal the
//! recorded one, or two `end` events of such a role that do not equal each other, is refused, so
//! a role whose refusal ahead of its first start left an `end` event and that started
//! again under the same episode earns no credit beside a peer's receipt, though the run that
//! followed was whole; nor is a
//! log written or joined by hand told apart; and a receipt handed over beside a copy of the log
//! that does not hold another role's exit event, as a copy cut ahead of it or kept to its own
//! role's lines, is refused, though its run was whole. The rule holds the exit events the
//! receipts record to each log and does not show that a role's transcripts came from the run of
//! those events, so a receipt of another run that is given this run's start and exit events as
//! its own is not told apart by it; a release among that receipt's cases is refused ahead of it,
//! by the word of its run if otherwise admissible. Two runs whose recorded exit events equal
//! each other in every
//! member, as the same readings behind two boots of one host would give them, are told apart
//! only by start events or acknowledgements that differ, by `end` events that differ within one
//! log, or by a recorded event that a log does not hold or holds outside its case's run.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::hardware_lane::defects::{ENDED, MAPPINGS_UNREAD, RELEASED_RECORDS, releases};
use crate::hardware_lane::record::keyed;
use crate::hardware_lane::{artifact_name, is_episode_name, shape};
use crate::json::{self, Integer, Object, Value};
use crate::ownership::{Opened, open_regular};
use crate::paths::single;
use crate::python::{equal, iterated, less, repr, str_of, truthy};
use crate::text::{Text, newlines, strip_str, text};

/// The words a reason names each transcript by, beside the extension the lane writes it under
/// behind the case's stem.
const TRANSCRIPTS: [(&str, &str); 2] =
    [("standard output", "stdout"), ("standard error", "stderr")];

/// The observer directory's name under a sweep's artifacts directory where the sweep is given none.
const OBSERVER: &str = "observer";

/// The most bytes the judge reads of a receipt, as the lane's and the fault controller's budget
/// of one in `hardware_host/facts.rs`.
pub(super) const RECEIPT_BYTES: usize = 16 << 20;

/// The most bytes the judge reads of an episode's observer log, as the observer's budget of its
/// log in `hardware_host/facts.rs`.
pub(super) const LOG_BYTES: usize = 64 << 20;

/// The most bytes the judge reads of one transcript, as the lane's budget of one in
/// `hardware_host/facts.rs`.
pub(super) const TRANSCRIPT_BYTES: usize = 64 << 20;

/// The words a reason opens with for a release case whose entry records an end digest: the case is
/// a release by what the manifest declares, and the pass's words for a null do not hold of it.
const DECLARED: &str = "is a release by its declared inputs";

/// The member of a case's exit event in which the lane writes the digest of its read of the
/// mappings file behind the case, where it is another digest than the one it read ahead of it.
const MAPPINGS_CHANGED: &str = "mappings_changed";

/// The member of a case's exit event in which the lane writes the one digest that its reads of
/// the mappings file ahead of the case and behind it both gave.
const MAPPINGS_UNCHANGED: &str = "mappings_unchanged";

/// The member of a role's `end` event in which the lane writes the `ordinal` of the exit event
/// that the last case of the role's receipt records: the event's link to the run it ends.
const LAST_EXIT: &str = "last_exit";

/// The name of the file in a run's directory in which the lane writes the run's word, and of the
/// member of each event of that run in which it writes the same word.
const INVOCATION: &str = "invocation";

/// The most bytes the judge takes as the file of a run's word. The lane writes 33 there: the 32
/// digits it draws and a line feed.
const WORD_BYTES: usize = 128;

/// The words that end the line of a custody notice, which a case that parks with its device
/// writes into its output, as `hardware_run/supervise.rs` holds them for the lane's look ahead
/// of a kill. That module is built on Linux alone, so this one holds the words again, and a case
/// holds them to the lane's declaration.
pub(super) const NOTICE_END: &str = "custody stays held until the host is contained";

/// The pairs of transcripts the cases of one judgment have claimed, each by the identity of the
/// receipt's directory, its device and inode, and the case's stem. The identity is the directory's
/// own, so another spelling of its path and a link to it name the same claim; a transcript's own
/// inode is no part of it.
type Claims = BTreeSet<((u64, u64), String)>;

/// What one judgment keeps across its receipts: the pairs of transcripts its cases have claimed,
/// and each receipt whose own files left no defect, in the order the receipts were read.
#[derive(Default)]
pub(super) struct Judgment {
    claims: Claims,
    whole: Vec<Whole>,
}

/// A receipt whose own files left no defect: its role as a reason writes it, each case it records,
/// the `end` event of its role that it was held to, the first behind its last recorded exit
/// event, and the events of the log it was held to; and the defect of item 10 of [`defect`],
/// where the receipt has one, which [`Judgment::unlogged`] reports.
struct Whole {
    role: Text,
    cases: Vec<Recorded>,
    end: Value,
    events: Events,
    offered: Option<Text>,
}

/// A case as a receipt records it: its `id` as a reason writes it, the start event it holds under
/// `start`, the acknowledgement it holds under `ack`, where that member is an object, the
/// events of its entry that the order judge reads,
/// and what it holds under `end`, the exit event of a
/// receipt whose own files left no defect.
struct Recorded {
    id: Text,
    start: Value,
    ack: Option<Value>,
    read: Vec<Value>,
    end: Value,
}

/// The events of the observer's log of a receipt's episode that the receipt is held to: every
/// event the log holds under the receipt's episode and profile, of any role and of any kind,
/// each the object its line holds, beside the place of that line among the log's nonblank lines
/// and whether a line feed ends the line. An event of another episode or profile is of no
/// case that a receipt of the judgment records, and is not kept. `role` is the section's `role`,
/// by which an event is the receipt's own role's, and `log` is the log's path as a
/// reason writes it.
struct Events {
    log: String,
    role: Value,
    held: Vec<(usize, bool, Value)>,
}

impl Events {
    /// The events of kind `kind`, each with its place: those of the receipt's own role where
    /// `own` holds, and those of every other role where it does not. An event of kind `end`
    /// counts only on a line that a line feed ends.
    fn of<'e>(&'e self, kind: &'e str, own: bool) -> impl Iterator<Item = (usize, &'e Value)> + 'e {
        self.held.iter().filter_map(move |(at, fed, event)| {
            let named = matches!(member(event, "kind"), Value::String(held) if *held == kind);
            let counts = named && (*fed || kind != "end");
            let role = equal(member(event, "role"), &self.role) == own;
            (counts && role).then_some((*at, event))
        })
    }

    /// The events of kind `kind` of every role, the receipt's own role's first.
    fn every<'e>(&'e self, kind: &'e str) -> impl Iterator<Item = &'e Value> + 'e {
        let (own, others) = (self.of(kind, true), self.of(kind, false));
        own.chain(others).map(|(_, event)| event)
    }

    /// The place of the first event, of any role and of any kind, that equals `copy` in every
    /// member, and none where the log holds no such event.
    fn place(&self, copy: &Value) -> Option<usize> {
        let mut held = self.held.iter();
        let found = held.find(|(_, _, event)| copied(event, copy));
        found.map(|(at, ..)| *at)
    }
}

/// `defect` returns the first reason the files beside `receipt` leave a role uncredited, and none
/// where each recorded case of `section`, the receipt's `hardware` section, has its files and the
/// log holds the role's end. `receipt`
/// is the path of the receipt's file as the judge resolved it ahead of the read of its bytes: behind
/// every link, or the spelling the judge was given where the path resolves to no file. The
/// receipt's own directory is that path's parent. `roles` is the `roles` of the manifest's profile,
/// which declares each role's cases with their witnesses.
///
/// The log is read once for a receipt, ahead of its cases. The recorded cases are then judged in the
/// receipt's order. Items 1 to 7 of the list below order the defects of one case, item 8 is
/// judged once for the receipt, where no recorded case has a defect, a defect of item 9,
/// computed within the case's checks, is reported where item 8
/// leaves none, and item 10, which is kept for the whole judgment, is judged where item 9
/// leaves none:
///
/// 1. The standard output transcript `<stem>.stdout` and the standard error transcript
///    `<stem>.stderr` in the receipt's own directory, with the stem [`artifact_name`] gives the
///    case's `id`. Each must open, through any links, as a regular file.
/// 2. The claim of that pair in `judgment`, which the caller keeps for one whole judgment: the
///    identity of the receipt's directory with the stem. A case that names a pair another case of
///    the judgment has claimed, of this receipt or of one read ahead of it, has a defect. Two
///    stems in one directory are two claims, and so is one stem in two directories.
/// 3. What the two transcripts print. Each is read to its end or to one byte past
///    [`TRANSCRIPT_BYTES`], and a read that fails is a defect.
///    Each is decoded as the lane's writer decodes it, as UTF-8 with each invalid sequence
///    replaced, `\r\n` and `\r` read as `\n` and white space stripped at both ends, and the two are
///    joined by one line feed, standard output first. The lines of that text that start with
///    `test result:` must be the case's `summary`, whole and in order. The case's `closed` must
///    equal what the lane's writer reads out of that text: the `closing` of the section's role
///    among `roles`, where it is a text that is not empty and that text holds it, and null
///    otherwise. A case whose entry records a truthy `killed` has a defect where a line of
///    either stream's decoded text, split by [`Text::splitlines`], ends with [`NOTICE_END`],
///    and the defect names the stream. The witnesses are those of
///    the case of the same `id` that `roles`, the `roles` of the manifest's profile, declares for
///    the section's role: the count of each in that text, without overlap, must be the count the
///    case's `witness_counts` records for it, and a recorded case the manifest does not declare
///    has a defect. That a summary is a passing one, and that a killed case needs none, is the
///    judgment of the pass over the receipt's own values; these reads hold the transcripts to what
///    the receipt records. A transcript longer than [`TRANSCRIPT_BYTES`] has a defect.
/// 4. The log `../observer/<episode>.jsonl` from that directory, for an `episode` that is one file
///    name by [`is_episode_name`]. It must open as a regular file of at most [`LOG_BYTES`] bytes of
///    UTF-8 text whose nonblank lines
///    are each one JSON document that repeats no member of an object, where `\n`, `\r\n` and a
///    lone `\r` each end a line. A line of another role's event that repeats a member leaves this
///    receipt with the defect
///    too.
/// 5. The log's events of kind `exit` that carry the section's `episode`, `profile` and `role` and
///    the case's `id`. One must stand, and the `status` of each must equal the case's `exit`, an
///    absent member read as null.
/// 6. The case's `end`: the exit event the lane's observer appended for the case, which the role
///    wrote whole into the receipt, and null where the role ran with no observer directory. It must
///    be an object, and one of those events of the log must equal it in every member. The log then
///    holds the exit event of the receipt's own run, where an event of another run of the role
///    under the same episode, of the same status, does not stand for it. The lane writes its word
///    of a read behind the case that gave no digest, `mappings_unread`, into that event as into
///    the case's entry, so the entry's member must be the event's: the same value, or no member
///    in both. The defect names the entry's word and the event's. The lane also writes the
///    digest of that read into the event, as `mappings_changed`, where it is another than the
///    digest it read ahead of the case: an event that holds the member is a defect of the case,
///    whatever `mappings_after` the entry records, and the defect names the event's digest.
///    Where both reads gave one digest, the lane writes it into the event as
///    `mappings_unchanged`: the entry's `mappings.sha256` and its `mappings_after` must each
///    equal an event's member of that name, and the defect names the event's digest. An entry
///    that records a text as its `mappings.sha256` beside an event that holds none of the
///    three members, or no text as its `mappings_unread` and neither of the other two, has a
///    defect: the lane writes one of them behind each case whose file it
///    read ahead of the case, and its word of an unread path is a text. So has one whose
///    event holds that word, a text, beside `mappings_unchanged`, or whose entry records a
///    `mappings_after` that is not null beside it, whatever the entry records ahead of the
///    case: a read that gave no digest leaves none behind the case. A truthy `killed` in
///    the entry of a role for which the manifest declares no `kill` is a defect, since the
///    lane kills a case of no other role. Each event of the entry that the order judge reads,
///    each item of its `observed` and its `killed` and its `ready` where each is truthy, must
///    be of the kind of its place, `observed`, `killed` or `ready`, and hold the case's `id`
///    as its `case`, and the defect names the place and the event; and it must equal, in
///    every member, an event of the log under the section's episode and profile that stands
///    ahead of that exit event and, where the log holds the case's `start`, behind it, and the
///    defect names the case, the event by the name the order judge finds it by, and the log.
///    Where the run of a recorded kill left a word, by [`kill_run`], the case's start event,
///    its kill and its exit event must each hold the word of the receipt's directory, and the
///    defect names the first that holds another or none. A look at the word's name in the
///    receipt's directory that fails otherwise than for want of an entry there is a defect
///    that names the path and the error.
///    For a case that is a release by its declaration these defects stand behind those of
///    items 7 to 9, which state the defects of its two observations in words of their own.
///    In a receipt of which a recorded case is a release by its declaration, what these
///    checks of the entry's events find of an event that the order judge finds by one of the
///    names of [`RELEASED_RECORDS`] is no defect of the case: the case is judged here by its
///    other events, and that finding is kept for item 10.
/// 7. For a case that is a release by its declaration, by [`releases`], whatever `mappings_after`
///    its entry records: the case's `start`, the start event the
///    lane's observer appended ahead of the case, and the log's events of kind `observed` that
///    carry the section's `episode`, `profile` and `role` and the case's `id`. One of the log's
///    events of kind `start` for that episode, profile, role and case must equal the case's `start`
///    in every member, and the defect of one that does not names the start event and the log. For
///    each name of [`RELEASED_RECORDS`], in their order, exactly one observation must carry that
///    `name`, its `detail` must equal the recorded `mappings.sha256`, and its line must stand
///    behind the first line that holds the case's `start`, behind the line of the name ahead of it
///    and ahead of the first line that holds the case's `end` and of the first line that
///    holds an exit event of the case equal to it by value. The defect names the first name
///    whose event does not stand so, and the log. Then the case's two transcripts, read as the
///    lane's relay reads them: each stream apart, up to its last line feed, split into lines, and
///    each line by [`observation`]. For each name of [`RELEASED_RECORDS`], exactly one line of
///    the two transcripts must state an observation of that name, and its detail must be the
///    recorded `mappings.sha256`. The defect names the first name the transcripts do not print
///    so. Each of these defects opens with the pass's words for a null end digest where the
///    entry's `mappings_after` is null, and with the words that the case is a release by its
///    declared inputs where it is not. A fault of [`releases`], which the pass returns ahead of
///    these reads, is a defect here.
/// 8. Behind every recorded case, the role's own end: the log's events of kind `end` that carry
///    the section's `episode`, `profile` and `role`, each on a line that `\n` or `\r\n` ends: a
///    line that a lone `\r` ends, or that nothing ends, holds no such event. One must stand
///    behind the first line that
///    holds the last recorded case's `end`; the first lines that hold the recorded cases' `end`
///    events must stand in the receipt's order, with no such `end` event between two of them,
///    and with no event of kind `start` of that episode, profile and role between two of them
///    that names another case than the second of the two, unless it equals a recorded `start`
///    that the log holds among its start events of that `start`'s case, and with none there
///    that names the second of the two and does not equal that case's `start`, where the log
///    holds that `start`, a check that stands behind the defects of the single cases;
///    each recorded case's `start` must equal one of the log's start events of the case,
///    a null or an absent `start` equal to none, and the defect names the
///    case;
///    for each recorded case whose `start` equals one of the log's start events of the case, the
///    first line that holds it must stand ahead of the first line that holds the case's `end`,
///    and no such `end` event, and no start event of the case that does not equal that `start`,
///    may stand between the two, and the defect names the case; for each recorded case behind
///    the first whose `start` equals one of the log's start events of the case, the first line
///    that holds it must stand behind the first line that holds the `end` of the case the
///    receipt records before it, and the defect names the case; no
///    event of kind `start` of that episode, profile and role may stand between the last of
///    those lines and the first such `end` event behind it; that `end` event must name the exit
///    event of the last of those lines, its `last_exit` and that event's `ordinal` in the log
///    both integers of one value, where a null, a float, a boolean and a text name nothing;
///    under that ordinal the log may hold no other exit event of that episode, profile and role
///    that does not equal that exit event;
///    and the `status` of that event, the
///    role's code when the lane appends the event, must be the integer 0. Python's `==` does not
///    decide here: `false` and `0.0` are other statuses. Where these rules leave no defect,
///    they are asked a second time with each recorded `start` and `end` at the first line
///    that holds an event of the case equal to it by value, and with a start event equal to a
///    `start` where it equals it by value, but for the rule of the case recorded before.
/// 9. Behind the role's end, for each recorded case that is a release by its declaration, in the
///    receipt's order, whether the release is of the receipt's own run. Where the one line of
///    each of the two observations stands in the same transcript, the selection's must stand
///    ahead of the release's there, and the defect names the transcript; no order is read
///    across the two transcripts. Then the word of the run: the file [`INVOCATION`] in the
///    receipt's own directory must open, through any links, as a regular file that holds a
///    word in the form [`run_word`] states, and the defect of a directory with no such file
///    names the file and the
///    cause. The case's `start`, the log's observation of each of the two names and the case's
///    `end`, in that order, must each hold that text as the member `invocation`, and the defect
///    names the first that holds another value or none, and the log. Then the entry's own
///    copies, among the events of the entry that the order judge reads: the items of its
///    `observed` and, where each is truthy, its `killed` and its `ready`, each under the name
///    the order judge finds it by, its `name` or, where that is falsy, its `kind`. For each
///    name of [`RELEASED_RECORDS`], in their order, exactly one of those events must hold that
///    name, of any `case`, it must stand under `observed`, and it must equal the log's
///    observation of that name in every member. The defect names the first name whose event the
///    entry does not hold so, and the log. Each of these defects opens as the defects of item 7
///    do. These checks stand behind items 1 to 8, so a receipt that one of those refuses is
///    refused by that item's sentence.
/// 10. Behind item 9, where a recorded case of the receipt is a release by its declaration:
///     each event of one of the names of [`RELEASED_RECORDS`] that an entry of the receipt
///     offers the order judge, whichever case the entry records. The recorded cases are read in
///     the receipt's order, and of each the items of its `observed` and then, where each is
///     truthy, its `killed` and its `ready`, each under the name the order judge finds it by.
///     An event so named must equal, in every member, one of the log's events of kind `observed`
///     that carry the section's `episode`, `profile` and `role` and the `id` of the entry that
///     holds it, and must hold the word of the run that item 9 read as its member `invocation`.
///     The defect names the case whose entry holds the first event that does not stand so, the
///     event's name and the log. The check reads no `conjunction`, and it asks nothing of an
///     event of another name or of a receipt that records no release. A release's own entry
///     passes it by item 9. Where the check leaves no defect, the first finding that item 6
///     kept of such an event, in the receipt's order, is the defect in its place: an event
///     that the log holds as an observation of its case with the run's word, and not within
///     that case's run in the entry's own spelling, is refused so. `defect` does not return
///     this defect: the receipt stands among
///     those whose own files left none, and [`Judgment::unlogged`] gives the defect as a reason
///     of its own, which the caller reports where the judgment leaves no other.
///
/// Values compare by Python's `==`, as the pass over a receipt's own values compares them, but
/// for an event that a receipt records and the `exit` of a case: each is held to the log's
/// event, and to the `status` of the exit event, by [`copied`], which also asks for each number
/// in the log's type; item 10 compares an event of a release's name by `==`, and what item 6
/// kept of that event, which asks for the log's spelling, stands behind it. The
/// caller has judged the receipt with [`judge_profile`](crate::hardware_lane::judge_profile), which
/// leaves no reason only where the section stands and its recorded `id`s are the declared ones in
/// their order. `defect` rests on none of that: an absent section, `cases` other than an array that
/// holds a case, and a case whose `id` is no text or whose stem is no single file name are defects
/// too.
///
/// A receipt with no defect is kept in `judgment`, with the start event and the exit event each of
/// its cases records and the exit, the start and the `end` events its log holds under its episode
/// and profile, for [`Judgment::apart`], and with its defect of item 10, for
/// [`Judgment::unlogged`].
pub(super) fn defect(
    receipt: &Path,
    section: Option<&Object>,
    roles: Option<&Object>,
    judgment: &mut Judgment,
) -> Option<Text> {
    let run = receipt.parent().unwrap_or(Path::new(""));
    let named = str_of(keyed(section, "role"));
    let found = match keyed(section, "cases") {
        Value::Array(cases) if !cases.is_empty() => {
            let role = declared_role(roles, section);
            let declared = declared_cases(role);
            let held = Held {
                run,
                directory: identity(run),
                role,
                declared,
                releasing: cases
                    .iter()
                    .any(|case| matches!(release(role, declared, case), Ok(Some(_)))),
                events: events(run, section, LOG_BYTES),
            };
            let claims = &mut judgment.claims;
            let mut places = Vec::new();
            let found = cases
                .iter()
                .find_map(|case| case_defect(&held, case, claims, &mut places));
            match (found, held.events) {
                (Some(defect), _) => Some(defect),
                (None, Err(unread)) => Some(unread),
                (None, Ok(events)) => {
                    let owns = || places.iter().filter_map(|place| place.own.as_ref());
                    let own = || owns().find_map(|own| own.as_ref().err().cloned());
                    // The rules of the role's end are asked twice: over the lines that hold the
                    // recorded events as the receipt spells them, and over the first lines
                    // that hold them by value.
                    let valued: Vec<Placed> = places.iter().map(Placed::valued).collect();
                    let found = end_defect(&events, &places, true)
                        .or_else(|| end_defect(&events, &valued, false))
                        .or_else(own);
                    // A role whose end leaves no defect has the `end` event it was held to.
                    let end = role_end(&events, &places).map(|(_, end)| end.clone());
                    if let (None, Some(end)) = (&found, end) {
                        let word = owns().find_map(|own| own.as_ref().ok());
                        let offered = word.and_then(|word| offered(&events, cases, word));
                        // Where the log holds each event of a release's name with the run's
                        // word, what the reads of its entry kept of such an event stands.
                        let kept = || places.iter().find_map(|place| place.named.clone());
                        let offered = offered.or_else(kept);
                        let mut whole = Whole::of(named.clone(), cases, events, end);
                        whole.offered = offered;
                        judgment.whole.push(whole);
                    }
                    found
                }
            }
        }
        _ => Some(Text::from("the receipt records no case")),
    };
    found.map(|defect| text!("role ", named, " uncredited by its run's files: ", defect))
}

impl Whole {
    /// The receipt of the role `role` whose recorded cases `cases` left no defect beside the log
    /// that gave `events`, and whose role was held to the `end` event `end` of that log.
    fn of(role: Text, cases: &[Value], events: Events, end: Value) -> Self {
        let cases = cases.iter().map(|case| {
            let ack = Some(member(case, "ack")).filter(|ack| shape::object(ack).is_ok());
            Recorded {
                id: str_of(member(case, "id")),
                start: member(case, "start").clone(),
                ack: ack.cloned(),
                read: chained(case).map(|(_, event)| event.clone()).collect(),
                end: member(case, "end").clone(),
            }
        });
        Self {
            role,
            cases: cases.collect(),
            end,
            events,
            offered: None,
        }
    }
}

impl Judgment {
    /// `unlogged` returns the reasons of item 10 of [`defect`]: one for each receipt of this
    /// judgment whose own files left no defect and of which an entry offers the order judge an
    /// event of a release's name that the run did not log, or that the log does not hold
    /// within its case's run, in the order the receipts were read.
    /// The caller reads them where the judgment leaves no other reason, behind
    /// [`Judgment::apart`], so each reason that stood without them stands as it did.
    pub(super) fn unlogged(&self) -> Vec<Text> {
        let reasons = self.whole.iter().filter_map(|held| {
            let (role, defect) = (&held.role, held.offered.as_ref()?);
            Some(text!(
                "role ",
                role,
                " uncredited by its run's files: ",
                defect
            ))
        });
        reasons.collect()
    }

    /// `apart` returns the reasons the receipts of this judgment whose own files left no defect are
    /// not receipts of one run, and none where they are, but for a whole run handed over as the
    /// limits below state it. One such receipt alone has at most the second or the seventh of
    /// the seven reasons
    /// below: the second by the two events its own case records, so that a receipt that keeps its start
    /// event and is given the exit event of an earlier run is refused; a receipt that is given
    /// both events of another run is not told. Each of two or more
    /// has at most one reason, the first of seven:
    ///
    /// 1. A case of its own whose recorded exit event holds no text `host` or no `monotonic_ns`
    ///    that is an integer of the observer's 64 unsigned bits. The lane's observer writes both
    ///    into every event. The events of two runs of the same course can differ in their clock
    ///    readings alone, `monotonic_ns` and the diagnostic wall reading `wall_diagnostic`, which
    ///    the comparison of whole events includes; the check rests on no wall reading, which can
    ///    step back, so an event without the two members ties its receipt to no run. The check
    ///    asks that the two members stand and does not show that the lane wrote them.
    /// 2. A case of its own whose recorded exit event reads its host's clock ahead of the start
    ///    event the case records, by the receipt's copy of each of the two against every event
    ///    of the log that equals the other by value, the other copy among them, which the log
    ///    holds with each number of the copy's type: the start event holds a text `host` and
    ///    such a
    ///    `monotonic_ns`
    ///    as well, the two events name the same host, and the exit event's reading is below the
    ///    start event's. The lane appends a case's start event ahead of the case and its exit
    ///    event behind it, so such a pair is of no one execution of the case. The check compares
    ///    the two readings of one case and no two roles' clocks. Equal readings give no reason,
    ///    and neither does a case whose start event lacks one
    ///    of the two members, or one whose two events name two hosts. An event of the log
    ///    that equals a copy by value and spells its reading as an integer is read beside
    ///    the copy, since a copy whose reading is a float holds no integer to compare.
    /// 3. A recorded exit event of any such receipt that the log this receipt was held to does not
    ///    hold, equal in every member and with each number of its type, by [`copied`]: the log must hold the exit event of every
    ///    recorded case of every such receipt, and not of its own receipt alone.
    /// 4. A recorded exit event of any such receipt beside which that log holds another exit event
    ///    of the same `episode`, `profile`, `role` and `case` that does not equal it: the log holds
    ///    more than one attempt of that case, and the receipts may be of two. Events that equal the
    ///    recorded one, as a repeated line does, are no second attempt.
    /// 5. A recorded exit event of any such receipt for whose `episode`, `profile`, `role` and
    ///    `case` that log holds a start event that does not equal the start event the case
    ///    records: an attempt that was cut ahead of its exit event leaves its start event alone.
    ///    Start events that equal the recorded one are no second attempt, and a log that holds
    ///    no start event of a peer's case has the seventh reason: each such receipt's own log
    ///    holds the start event of each of its cases, by [`defect`]. The same holds of an
    ///    acknowledgement, behind the start events: an event of kind `ack` of that `episode`,
    ///    `profile`, `role` and `case` that does not equal the one the case records under `ack`,
    ///    or any such event where the case records none, is another attempt's, since a role
    ///    acknowledges a readiness once ahead of its case.
    /// 6. An event of kind `end` in that log, on a line that a line feed ends, that carries
    ///    the `episode`, the `profile` and the `role` of the `end` event that any such receipt's
    ///    role was held to in its own log, the first behind its last recorded exit event, and
    ///    that does not equal that event: one attempt of a role
    ///    appends at most one `end` event, so the log holds more than one attempt of that role,
    ///    also
    ///    where the other attempt was refused ahead of its first start and left no start and
    ///    no exit event, or it is a copy that ends the role otherwise than the role's own log
    ///    does. Events that equal that event, as a repeated line does, are one
    ///    attempt, and one that differs in a clock reading alone is another. Or, where the log
    ///    holds no such other `end` event, a log that does not hold that `end` event itself
    ///    behind the first line that holds the exit event the last case of that receipt
    ///    records: one run appends a role's `end` event behind the role's last exit event, so
    ///    a log that lacks it, or holds it ahead of that exit event alone, is no log of the
    ///    run.
    /// 7. An event that a recorded case of any such receipt holds and that the log does not hold,
    ///    equal in every member: its acknowledgement and its start event, where it records one,
    ///    and each event of its entry that the order judge reads. Or, where the log holds each
    ///    of them and each recorded exit event, a recorded event whose `ordinal` is no
    ///    integer, an absent one and a boolean among them, or one that stands in the log
    ///    behind a recorded event of a higher ordinal or of its own ordinal, each by the first
    ///    line that holds it: the order judge orders the recorded events by their ordinals,
    ///    and the observer numbers an event as it appends it, each with an integer of its own,
    ///    so a log that holds two of them
    ///    in the other order, or under one ordinal, was not written by the run the receipts
    ///    record. Two recorded events that one line holds are one event. A receipt judged
    ///    alone is held to this check over the events it records itself. The check passes over
    ///    an event that the order judge finds by a release's name in a receipt that item 10
    ///    of [`defect`] refuses: that item's reason names such an event, and
    ///    [`Judgment::unlogged`] gives it where no other stands.
    ///
    /// A reason names its receipt's role and, by its kind, the case, or the log with the role and
    /// the case of the first event the log lacks, holds from two attempts or holds out of the
    /// order of the ordinals, or the log with the
    /// first role of which it holds such an `end` event. The receipts are
    /// taken in the
    /// order of their roles' names, for the reasons and for the first event alike, and a receipt's
    /// cases in the receipt's order. So for one set of receipts whose files left no defect, and
    /// where no log changes between the reads, the reasons do not depend on the order in which
    /// the receipts were read. Which receipts are in
    /// that set can depend on it: a pair of transcripts that two receipts of one directory claim
    /// is decided by the reading order, as [`defect`] states, and the receipt read second has the
    /// defect. Two receipts of one role, of which the pass ahead of these reads leaves none, keep
    /// the order they were read in.
    ///
    /// No directory and no log's identity is compared. Receipts under one directory read one log,
    /// which holds each one's own exit events by [`defect`], and receipts under two directories
    /// are of one run where each log holds the run's events. Each receipt reads its log on its
    /// own and under no lock, so a log that changes between two reads can give a reason. A rerun
    /// under the first run's episode whose roles append to the first run's log is not told apart
    /// where the other attempt left no start and no exit event of a judged role and case, no
    /// acknowledgement of such a case and no
    /// `end` event of a judged role; a whole
    /// pair whose log holds an exit event, a start event or an acknowledgement of such a case that
    /// does not equal the
    /// recorded one, or an `end` event of such a role that does not equal the one its receipt is
    /// held to, is refused,
    /// so a role whose refusal ahead of its first start left an `end` event and that
    /// started again under the same episode earns no credit beside a peer's receipt; nor
    /// is a log written or joined by hand told apart; and a receipt handed over beside a copy of
    /// the log that does not hold another role's exit event, as a copy cut ahead of it or kept to
    /// its own role's lines, is refused, though its run was whole. The rule holds the exit
    /// events the receipts record to each log and does not show that a role's transcripts came
    /// from the run of those events, so a receipt of another run that is given this run's start
    /// and exit events as its own is not told apart by it; [`defect`] refuses a release among
    /// that receipt's cases, by the word of its run if otherwise admissible. Two runs whose
    /// recorded exit events equal
    /// each other in every member, as the same readings behind two boots of one host would give
    /// them, are told apart only by start events, acknowledgements or `end` events
    /// that differ, or by a recorded event that a log does not hold or holds outside its case's
    /// run.
    pub(super) fn apart(&self) -> Vec<Text> {
        let mut whole: Vec<&Whole> = self.whole.iter().collect();
        let lone = whole.len() < 2;
        whole.sort_by(|one, other| one.role.cmp(&other.role));
        let owned = || {
            whole.iter().flat_map(|other| {
                let cases = other.cases.iter();
                cases.map(move |case| (*other, case))
            })
        };
        let recorded = || owned().map(|(other, case)| (&other.role, case));
        // The order judge orders the events the receipts record by their ordinals, and the
        // observer numbers an event as it appends it: each log holds each recorded event, and
        // holds them in the order of their ordinals. An event of a release's name in a receipt
        // that item 10 of `defect` refuses is left to that item's reason, which names it.
        let ordered = |held: &Whole| {
            let log = &held.events.log;
            let mut placed = Vec::new();
            for (other, case) in owned() {
                let role = &other.role;
                for (words, event) in case.events() {
                    if other.offered.is_some() && release_name(event).is_some() {
                        continue;
                    }
                    let Some(at) = held.events.place(event) else {
                        return Some(text!(
                            "the observer's log ",
                            log,
                            " does not hold ",
                            words,
                            " the receipt of role ",
                            role,
                            " records for ",
                            case.id
                        ));
                    };
                    placed.push((at, role, case, words, member(event, "ordinal")));
                }
            }
            placed.sort_by_key(|(at, ..)| *at);
            let mut before: Option<(usize, &Value)> = None;
            for (at, role, case, words, ordinal) in placed {
                // The observer numbers each event it appends with an integer, so a recorded
                // event that holds another value there, a boolean among them, has no place in
                // the order of one log.
                if !matches!(ordinal, Value::Integer(_)) {
                    return Some(text!(
                        words,
                        " the receipt of role ",
                        role,
                        " records for ",
                        case.id,
                        " holds no integer as its ordinal"
                    ));
                }
                // Two recorded events that one line holds are one event. Behind another line
                // the ordinal rises: the observer gives no two events of a log one number.
                let said = match before {
                    Some((place, _)) if place == at => None,
                    Some((_, higher)) if less(ordinal, higher) == Some(true) => {
                        Some(" stands behind an event of a higher ordinal")
                    }
                    Some((_, same)) if equal(ordinal, same) => {
                        Some(" stands behind another event of its ordinal")
                    }
                    _ => None,
                };
                if let Some(said) = said {
                    return Some(text!(
                        "the observer's log ",
                        log,
                        " holds the events the receipts record in another order than their \
                         ordinals: ",
                        words,
                        " of role ",
                        role,
                        " for ",
                        case.id,
                        said
                    ));
                }
                before = Some((at, ordinal));
            }
            None
        };
        let reason = |held: &Whole| {
            if let Some(case) = held.cases.iter().find(|case| !lone && !stamped(&case.end)) {
                return Some(text!(
                    case.id,
                    " records an exit event with no host or no clock reading of its run"
                ));
            }
            if let Some(case) = held.cases.iter().find(|case| case.reversed(&held.events)) {
                return Some(text!(
                    case.id,
                    " records an exit event that reads its host's clock ahead of its start event"
                ));
            }
            if lone {
                return ordered(held);
            }
            let log = &held.events.log;
            let holds = |end: &Value| held.events.every("exit").any(|event| copied(event, end));
            if let Some((role, case)) = recorded().find(|(_, case)| !holds(&case.end)) {
                return Some(text!(
                    "the observer's log ",
                    log,
                    " does not hold the exit event the receipt of role ",
                    role,
                    " records for ",
                    case.id
                ));
            }
            let twice = |end: &Value| {
                let exits = held.events.every("exit");
                exits
                    .filter(|event| attempt(event, end))
                    .any(|event| !copied(event, end))
            };
            if let Some((role, case)) = recorded().find(|(_, case)| twice(&case.end)) {
                return Some(text!(
                    "the observer's log ",
                    log,
                    " holds more than one attempt: an exit event of role ",
                    role,
                    " for ",
                    case.id,
                    " other than the one its receipt records"
                ));
            }
            // One attempt of a case leaves one start event and at most one acknowledgement, so
            // another of either kind for a recorded case is another attempt's.
            let another = |kind: &str, case: &Recorded| {
                let events = held.events.every(kind);
                let mut events = events.filter(|event| attempt(event, &case.end));
                match (kind, &case.ack) {
                    ("start", _) => events.any(|event| !copied(event, &case.start)),
                    (_, Some(ack)) => events.any(|event| !copied(event, ack)),
                    (_, None) => events.next().is_some(),
                }
            };
            let restarted = recorded().find(|(_, case)| another("start", case));
            let found = restarted.map(|found| ("start", found));
            let again = || recorded().find(|(_, case)| another("ack", case));
            let found = found.or_else(|| again().map(|found| ("ack", found)));
            let Some((kind, (role, case))) = found else {
                // One attempt of a role appends at most one `end` event, and each log of the
                // judgment holds the run's events: an `end` event of a judged role that is not
                // the one its receipt was held to is another attempt's, or another copy's.
                let again = |other: &&&Whole| {
                    let own = |event: &&Value| {
                        let named = ["episode", "profile", "role"];
                        let same = |key: &&str| equal(member(event, key), member(&other.end, key));
                        named.iter().all(same)
                    };
                    let mut ends = held.events.every("end").filter(own);
                    ends.any(|event| !copied(event, &other.end))
                };
                let Some(ended) = whole.iter().find(again) else {
                    // One run appends a role's `end` event behind the role's last exit event,
                    // and each log of the judgment holds the run's events: a log that lacks a
                    // judged role's `end` event, or holds it ahead of that exit event, is no
                    // log of the run.
                    let unended = |other: &&&Whole| {
                        let last = other.cases.last();
                        let last = last.and_then(|case| held.events.place(&case.end));
                        let (own, others) =
                            (held.events.of("end", true), held.events.of("end", false));
                        let behind = |at: usize| last.is_some_and(|last| last < at);
                        !own.chain(others)
                            .any(|(at, event)| behind(at) && copied(event, &other.end))
                    };
                    let Some(unended) = whole.iter().find(unended) else {
                        return ordered(held);
                    };
                    return Some(text!(
                        "the observer's log ",
                        log,
                        " does not hold the end event of role ",
                        unended.role,
                        " behind the exit event of that role's last case"
                    ));
                };
                let role = &ended.role;
                return Some(text!(
                    "the observer's log ",
                    log,
                    " holds more than one attempt: an end event of role ",
                    role,
                    " other than the one its receipt is held to"
                ));
            };
            let id = &case.id;
            let said = match kind {
                "ack" => "an acknowledgement of role ",
                _ => "a start event of role ",
            };
            Some(text!(
                "the observer's log ",
                log,
                " holds more than one attempt: ",
                said,
                role,
                " for ",
                id,
                " other than the one its receipt records"
            ))
        };
        let reasons = whole.iter().filter_map(|held| {
            let reason = reason(held)?;
            let role = &held.role;
            Some(text!(
                "role ",
                role,
                " uncredited by its run's files: ",
                reason
            ))
        });
        reasons.collect()
    }
}

/// Whether the event `event`, an exit event or a start event, holds the two members by which the
/// lane's observer stamps an event with its run's host and clock: a text `host`, and a
/// `monotonic_ns` that is an integer of 64 unsigned bits.
fn stamped(event: &Value) -> bool {
    let reading = match member(event, "monotonic_ns") {
        Value::Integer(reading) => {
            Integer::from(0_u64) <= *reading && *reading <= Integer::from(u64::MAX)
        }
        _ => false,
    };
    reading && matches!(member(event, "host"), Value::String(_))
}

impl Recorded {
    /// Each event the case records, with the words a reason names it by, in the order in which
    /// a reason takes them: its acknowledgement, its start event, the events of its entry that
    /// the order judge reads, and its exit event. The order is not that of a run's appends,
    /// which the check of the log's order reads from the log's lines.
    fn events(&self) -> impl Iterator<Item = (Text, &Value)> {
        fn named<'v>(words: &'static str) -> impl Fn(&'v Value) -> (Text, &'v Value) {
            move |event| (Text::from(words), event)
        }
        let ack = self.ack.iter().map(named("the acknowledgement"));
        let start = std::iter::once(&self.start).map(named("the start event"));
        let read = self.read.iter();
        let read = read.map(|event| (text!("the event ", repr(chain_name(event))), event));
        let end = std::iter::once(&self.end).map(named("the exit event"));
        ack.chain(start).chain(read).chain(end)
    }

    /// Whether an exit event of the case reads its host's clock ahead of a start event of it,
    /// by [`backward`]. The exit events are those of `events` that equal the
    /// recorded one by value, each against the start event the case records, and the start
    /// events those that equal the recorded one by value, each against the exit event the
    /// case records. The log holds each recorded event as the copy spells it, by [`copied`],
    /// so the receipt's own two are among them; an event of the log that equals a copy and
    /// spells a reading otherwise counts as well, since a copy whose reading is a float is
    /// not stamped and would hide the integer the log holds beside it.
    fn reversed(&self, events: &Events) -> bool {
        let (start, end) = (&self.start, &self.end);
        let mut exits = events.every("exit").filter(|event| equal(event, end));
        let mut starts = events.every("start").filter(|event| equal(event, start));
        exits.any(|exit| backward(start, exit)) || starts.any(|begun| backward(begun, end))
    }
}

/// Whether the exit event `end` reads its host's clock ahead of the start event `start`: both
/// stamped, by [`stamped`], with one `host`, and the `monotonic_ns` of `end` below that of
/// `start`.
fn backward(start: &Value, end: &Value) -> bool {
    let below = matches!(
        (member(end, "monotonic_ns"), member(start, "monotonic_ns")),
        (Value::Integer(end), Value::Integer(start)) if end < start
    );
    let hosted = equal(member(start, "host"), member(end, "host"));
    below && hosted && stamped(start) && stamped(end)
}

/// Whether the log's event `event` is the event `copy` that a receipt records: equal in every
/// member by Python's `==`, and with each number spelled as the copy spells it, so that an
/// integer and the float or the boolean of its value are two. The lane writes a receipt's copy
/// from the values it appends.
fn copied(event: &Value, copy: &Value) -> bool {
    equal(event, copy) && json::line_sorted(event) == json::line_sorted(copy)
}

/// Whether `event` carries the `episode`, `profile`, `role` and `case` of the exit event `end`, the
/// four members by which an event names the case it starts or ends.
fn attempt(event: &Value, end: &Value) -> bool {
    let named = ["episode", "profile", "role", "case"];
    let same = |key: &&str| equal(member(event, key), member(end, key));
    named.iter().all(same)
}

/// What the cases of one receipt are held to: the run directory with its identity, the role the
/// manifest declares for the receipt with its cases, whether one of the receipt's recorded
/// cases is a release by its declaration, and the role's events in the log.
struct Held<'a> {
    run: &'a Path,
    directory: Result<(u64, u64), String>,
    role: Option<&'a Object>,
    declared: &'a [Value],
    releasing: bool,
    events: Result<Events, Text>,
}

/// Where the log holds the two events a recorded case names: the case's `id`; the place of the
/// first of the log's start events of the case that equals the case's `start`, with that
/// `start`, and none where the log holds no such event; the place of the first of its exit
/// events that equals the case's `end`; under `valued`, the places of the first of those start
/// events and of the first of those exit events that equal the recorded one by value, which
/// stand at the places above or ahead of them; and,
/// for a case that is a release and whose own files leave no other defect, what item 9 of
/// [`defect`] leaves of it, which is judged behind the role's end: its first defect, or the
/// word of the run that the receipt's directory holds. Where item 9 leaves no defect, the
/// place holds in the word's stead the first defect of the events of the entry that the
/// order judge reads, as item 6 of [`defect`] states them, where they leave one. Under `named`
/// the place holds, for a case of a receipt that records a release, what item 6 finds of the
/// entry's events of a release's name, which item 10 reports.
struct Placed<'a> {
    case: &'a Value,
    start: Option<(usize, &'a Value)>,
    exit: usize,
    valued: (Option<usize>, usize),
    own: Option<Result<Value, Text>>,
    named: Option<Text>,
}

impl Placed<'_> {
    /// The case with its two events at the first lines that hold them by value, and with no
    /// defect of its own.
    fn valued(&self) -> Self {
        let (started, exit) = self.valued;
        Self {
            case: self.case,
            start: self.start.and_then(|(_, start)| Some((started?, start))),
            exit,
            valued: self.valued,
            own: None,
            named: None,
        }
    }
}

/// The role `section` names among `roles`, the `roles` of the manifest's profile, where they hold
/// it as an object, and none otherwise.
fn declared_role<'a>(roles: Option<&'a Object>, section: Option<&Object>) -> Option<&'a Object> {
    let role = shape::string(keyed(section, "role")).ok();
    let role = role.and_then(|role| roles?.get_text(role));
    role.and_then(|role| shape::object(role).ok())
}

/// The cases the manifest declares for `role`, where it holds an array of cases, and none
/// otherwise.
fn declared_cases(role: Option<&Object>) -> &[Value] {
    match keyed(role, "cases") {
        Value::Array(cases) => cases,
        _ => &[],
    }
}

/// The identity of the directory `run`: its device and inode behind every link. An empty path is
/// the working directory.
///
/// # Errors
///
/// `identity` returns the text of the status read's error.
fn identity(run: &Path) -> Result<(u64, u64), String> {
    let run = match run.as_os_str().is_empty() {
        true => Path::new("."),
        false => run,
    };
    let held = fs::metadata(run).map_err(|error| error.to_string())?;
    Ok((held.dev(), held.ino()))
}

/// The first defect of the recorded case `case` among what `held` holds its receipt to and the
/// claims `claims` of the judgment's earlier cases, as items 1 to 7 of [`defect`] order them. A
/// case whose two
/// transcripts open claims them, and one whose recorded exit event stands in the log adds the
/// places of its two events to `at`; a case with a defect ahead of that match adds
/// nothing.
fn case_defect<'a>(
    held: &Held,
    case: &'a Value,
    claims: &mut Claims,
    at: &mut Vec<Placed<'a>>,
) -> Option<Text> {
    let run = held.run;
    let entry = shape::object(case).ok();
    let id = keyed(entry, "id");
    let named = shape::string(id).ok();
    let named = named.map(|name| (name, artifact_name(name).to_string()));
    let Some((name, stem)) = named.filter(|(_, stem)| single(OsStr::new(stem))) else {
        let id = repr(id);
        return Some(text!("a recorded case names no transcript by its id ", id));
    };
    let mut opened = Vec::new();
    for (stream, extension) in TRANSCRIPTS {
        let path = run.join(format!("{stem}.{extension}"));
        match regular(&path) {
            Ok(file) => opened.push((stream, path, file)),
            Err(cause) => {
                let at = shown(&path);
                return Some(text!(
                    name,
                    " has no ",
                    stream,
                    " transcript at ",
                    at,
                    ": ",
                    cause
                ));
            }
        }
    }
    let own = match &held.directory {
        Ok(directory) => (*directory, stem),
        Err(cause) => {
            let at = shown(run);
            return Some(text!(
                name,
                " has no transcripts of its own: the directory ",
                at,
                " cannot be read: ",
                cause
            ));
        }
    };
    if claims.contains(&own) {
        let (stem, at) = (Text::from(own.1.as_str()).repr(), shown(run));
        return Some(text!(
            name,
            " has no transcripts of its own: a case judged ahead of it claims the stem ",
            stem,
            " in ",
            at
        ));
    }
    claims.insert(own);
    let printed = match told(name, entry, held, opened, TRANSCRIPT_BYTES) {
        Ok(printed) => printed,
        Err(defect) => return Some(defect),
    };
    let events = match &held.events {
        Ok(events) => events,
        Err(cause) => return Some(text!(name, " has no exit event: ", cause)),
    };
    let log = &events.log;
    let own = events.of("exit", true);
    let own: Vec<(usize, &Value)> = own
        .filter(|(_, event)| equal(member(event, "case"), id))
        .collect();
    if own.is_empty() {
        return Some(text!(
            name,
            " has no exit event in the observer's log ",
            log
        ));
    }
    let exit = keyed(entry, "exit");
    let mut statuses = own.iter().map(|(_, event)| member(event, "status"));
    if let Some(other) = statuses.find(|status| !copied(status, exit)) {
        let (exit, other) = (repr(exit), repr(other));
        return Some(text!(
            name,
            " exited ",
            exit,
            " by its receipt and ",
            other,
            " by its exit event"
        ));
    }
    let end = keyed(entry, "end");
    if shape::object(end).is_err() {
        let end = repr(end);
        return Some(text!(
            name,
            " records no exit event of its run: its end is ",
            end
        ));
    }
    let Some(&(ended, _)) = own.iter().find(|(_, event)| copied(event, end)) else {
        return Some(text!(
            name,
            " records an exit event that is not in the observer's log ",
            log
        ));
    };
    let start = keyed(entry, "start");
    let starts = events.of("start", true);
    let starts: Vec<(usize, &Value)> = starts
        .filter(|(_, event)| equal(member(event, "case"), id))
        .collect();
    let started = starts.iter().find(|(_, event)| copied(event, start));
    let started = started.map(|(at, _)| *at);
    // An event of the log that equals a recorded one by value and spells a number otherwise
    // is no copy, and it still bounds the case: the first line that holds each of the two by
    // value.
    let first = |held: &[(usize, &Value)], copy: &Value| {
        let first = held.iter().find(|(_, event)| equal(event, copy));
        first.map(|(at, _)| *at)
    };
    let exited = first(&own, end).unwrap_or(ended);
    at.push(Placed {
        case: id,
        start: started.map(|at| (at, start)),
        exit: ended,
        valued: (first(&starts, start), exited),
        own: None,
        named: None,
    });
    // The log holds `end` in every member, so the word of `end` is the word the lane appended.
    let (recorded, logged) = (unread_word(case), unread_word(end));
    let same = match (recorded, logged) {
        (Some(recorded), Some(logged)) => equal(recorded, logged),
        (recorded, logged) => recorded.is_none() && logged.is_none(),
    };
    if !same {
        let recorded = recorded.map_or_else(
            || Text::from("no word"),
            |word| text!("the word ", repr(word)),
        );
        let logged = logged.map_or_else(|| "none".to_owned(), repr);
        return Some(text!(
            name,
            " records ",
            recorded,
            " of its read behind the case, and its exit event holds ",
            logged
        ));
    }
    // The lane writes this member only where its read behind the case gave another digest than
    // the one ahead of it, so the exit event of no credited case holds it, whatever the entry
    // records as its two digests.
    let event = shape::object(end).ok();
    if let Some(changed) = event.and_then(|event| event.get(MAPPINGS_CHANGED)) {
        return Some(text!(
            name,
            " ended on another mappings digest than it started on: its exit event holds ",
            repr(changed)
        ));
    }
    // The lane writes this member where both of its reads gave one digest, so the entry's two
    // digests, which are the receipt's own, must each be that digest.
    let before = keyed(shape::object(keyed(entry, "mappings")).ok(), "sha256");
    let after = keyed(entry, "mappings_after");
    // The lane's word of a read behind the case that gave no digest is a text, and such a read
    // leaves no digest behind the case: the word stands beside none, neither the event's
    // digest of both reads nor a digest that the entry records behind the case.
    let beside = |word: &Value| {
        text!(
            name,
            " records a mappings digest behind the case where its exit event holds the lane's \
             word of a read that gave none: ",
            repr(word)
        )
    };
    match event.and_then(|event| event.get(MAPPINGS_UNCHANGED)) {
        Some(read) if equal(before, read) && equal(after, read) => {
            if let Some(word @ Value::String(_)) = logged {
                return Some(beside(word));
            }
        }
        Some(read) => {
            return Some(text!(
                name,
                " records another mappings digest than the lane read: its exit event holds ",
                repr(read)
            ));
        }
        // The lane writes one of its three members into the exit event of a case whose file it
        // read ahead of the case. An event that holds no digest of both reads is of a read
        // behind the case that gave none: it holds the lane's word, which is a text, and the
        // entry records no digest behind the case. An event that holds no text there leaves
        // the equality of the entry's two digests to the receipt's own word.
        None => {
            let word = logged.filter(|word| matches!(word, Value::String(_)));
            if word.is_none() && matches!(before, Value::String(_)) {
                return Some(text!(
                    name,
                    " records a mappings digest where its exit event holds no outcome of the \
                     lane's read behind the case"
                ));
            }
            if let Some(word) = word.filter(|_| !matches!(after, Value::Null)) {
                return Some(beside(word));
            }
        }
    }
    // The lane appends each event that the order judge reads from a case's entry, its kill, its
    // readiness and each observation, between the case's start event and its exit event and
    // writes it whole into the entry, so the log holds each of them within the case's run.
    let within = |at: usize| started.is_none_or(|started| started < at) && at < ended;
    let logged = |copy: &Value| {
        let mut held = events.held.iter();
        held.any(|(at, _, event)| within(*at) && copied(event, copy))
    };
    let lost = |named: Option<bool>| {
        // `named` selects the events that this asking reads: those that the order judge finds
        // by a release's name, every other event, or all of them where it is none.
        let read = |event: &Value| named.is_none_or(|named| release_name(event).is_some() == named);
        let chosen = || chained(case).filter(|(_, event)| read(event));
        let killed = Some(keyed(entry, "killed")).filter(|killed| truthy(killed) && read(killed));
        // The lane kills a case only in a role whose declaration holds `kill`, so a kill that
        // the entry of another role records is no kill of the lane.
        let kills = held.role.is_some_and(|role| role.get("kill").is_some());
        if !kills && killed.is_some() {
            return Some(text!(
                name,
                " records a kill in a role for which the manifest declares none"
            ));
        }
        // The lane writes a kill under `killed`, a readiness under `ready` and an observation
        // under `observed`, each with the name of the case it appended it for, so an event of
        // another kind or of another case fills no such place of the entry.
        let fits = |slot: &str, copy: &Value| {
            let kind = matches!(member(copy, "kind"), Value::String(kind) if *kind == slot);
            kind && equal(member(copy, "case"), id)
        };
        if let Some((slot, other)) = chosen().find(|(slot, copy)| !fits(slot, copy)) {
            return Some(text!(
                name,
                " records under ",
                slot,
                " the event ",
                repr(chain_name(other)),
                ", which is no event of that kind for the case"
            ));
        }
        let Some((_, lost)) = chosen().find(|(_, copy)| !logged(copy)) else {
            // The log holds the kill the entry records, so its word is the word the lane
            // appended it with.
            let unworded = killed.and_then(|killed| kill_run(run, log, [start, killed, end]));
            return unworded.map(|defect| text!(name, " records a kill: ", defect));
        };
        Some(text!(
            name,
            " records the event ",
            repr(chain_name(lost)),
            " that the observer's log ",
            log,
            " does not hold between the case's start event and its exit event"
        ))
    };
    // In a receipt that records a release, what these reads find of an event of a release's
    // name is no defect of the case: it is kept in the case's place for the last reason of
    // the judgment, and the case is judged by its other events. Every other receipt is judged
    // by all of them here.
    let others = held.releasing.then_some(false);
    let kept = |at: &mut Vec<Placed<'a>>| {
        if let (true, Some(place)) = (held.releasing, at.last_mut()) {
            place.named = lost(Some(true));
        }
    };
    // `told` found the case among the role's declared cases, so the role, the declared case
    // and the entry stand.
    let (digest, entry) = match (release(held.role, held.declared, case), entry) {
        (Ok(Some(digest)), Some(entry)) => (digest, entry),
        (Ok(_), _) => {
            let found = lost(others);
            if found.is_none() {
                kept(at);
            }
            return found;
        }
        (Err(fault), _) => {
            return Some(text!(name, " has a release that cannot be judged: ", fault));
        }
    };
    let null = matches!(entry.get("mappings_after"), Some(Value::Null));
    let said = if null { ENDED } else { DECLARED };
    let Some(started) = started else {
        return Some(text!(
            name,
            " ",
            said,
            ": the observer's log ",
            log,
            " does not hold the start event the case records"
        ));
    };
    let observed = events.of("observed", true);
    let observed: Vec<(usize, &Value)> = observed
        .filter(|(_, event)| equal(member(event, "case"), id))
        .collect();
    let mut behind = started;
    let mut observations = Vec::new();
    for record in RELEASED_RECORDS {
        let at = placed(&observed, record, digest);
        let Some((at, event)) = at.filter(|(at, _)| behind < *at && *at < exited) else {
            let record = Text::from(record).repr();
            return Some(text!(
                name,
                " ",
                said,
                ": the observer's log ",
                log,
                " does not hold one observation ",
                record,
                " of the case with the recorded digest, the selection behind the case's start \
                 and ahead of the release, and both ahead of the case's exit"
            ));
        };
        behind = at;
        observations.push(event);
    }
    for record in RELEASED_RECORDS {
        let mut lines = printed.iter().filter(|(_, name, _)| name == record);
        let once = match (lines.next(), lines.next()) {
            (Some((_, _, detail)), None) => {
                matches!(digest, Value::String(held) if *held == detail.as_str())
            }
            _ => false,
        };
        if !once {
            let record = Text::from(record).repr();
            return Some(text!(
                name,
                " ",
                said,
                ": the case's transcripts do not print the observation ",
                record,
                " once, with the recorded digest"
            ));
        }
    }
    // Items 1 to 7 leave no defect of the case. What is left to show is that the release is this
    // run's; the defect, or the run's word, is kept in the case's place and read behind item 8,
    // and in the word's stead the defect of an event of the entry that the log does not hold,
    // which for a release's two observations the checks above and those of its own run state
    // in their words.
    let own = own_run(run, log, &printed, [start, end], &observations, entry);
    let own = own.map_err(|defect| text!(name, " ", said, ": ", defect));
    if let Some(place) = at.last_mut() {
        place.own = Some(own.and_then(|word| lost(others).map_or(Ok(word), Err)));
    }
    kept(at);
    None
}

/// The lane's word of its read behind a case, `mappings_unread`, as `holder` holds it, a case's
/// entry or its exit event, and none where `holder` is no object or holds no such member.
fn unread_word(holder: &Value) -> Option<&Value> {
    shape::object(holder).ok()?.get(MAPPINGS_UNREAD)
}

/// The `end` event that a role's receipt is held to, with its place: the first of `events` behind
/// the exit event of the last of `places`, and none where the receipt records no such place or
/// the log holds no such event.
fn role_end<'e>(events: &'e Events, places: &[Placed]) -> Option<(usize, &'e Value)> {
    let exit = places.last()?.exit;
    events.of("end", true).find(|(at, _)| exit < *at)
}

/// The defect of the role's own end among `events`, behind the recorded cases whose events stand
/// at `places`, in the receipt's order, as item 8 of [`defect`] states it, and none where the
/// role's `end` event names its last exit event and holds the status 0. Where `spelled` holds,
/// `places` are those of the lines that hold the recorded events as the receipt spells them,
/// and a start event is the recorded one by [`copied`]. Where it does not, they are the first
/// lines that hold the recorded events by value, a start event is the recorded one by value,
/// and a case's start event is not held behind the exit event of the case before it: a second
/// spelling of a recorded event bounds its case by these rules as the copy does, so that an
/// `end` event or another start event behind it is not passed over for its spelling.
fn end_defect(events: &Events, places: &[Placed], spelled: bool) -> Option<Text> {
    let same = |event: &Value, copy: &Value| match spelled {
        true => copied(event, copy),
        false => equal(event, copy),
    };
    let log = &events.log;
    let exit = places.last().map(|place| place.exit);
    let Some((exit, (at, end))) = exit.zip(role_end(events, places)) else {
        return Some(text!(
            "the observer's log ",
            log,
            " holds no end event of the role behind its last case's exit event"
        ));
    };
    let ended = |from, to| events.of("end", true).any(|(at, _)| from < at && at < to);
    // A run of the role starts with its first case, so a start event between two recorded exit
    // events that names another case than the second, and repeats no recorded start, is a rerun.
    let rerun = |pair: &[Placed]| {
        let recorded = |event| {
            let mut starts = places.iter().filter_map(|place| place.start);
            starts.any(|(_, start)| same(event, start))
        };
        events.of("start", true).any(|(at, event)| {
            let between = pair[0].exit < at && at < pair[1].exit;
            between && !equal(member(event, "case"), pair[1].case) && !recorded(event)
        })
    };
    let mut pairs = places.windows(2);
    let split = |pair: &[Placed]| ended(pair[0].exit, pair[1].exit) || rerun(pair);
    let disordered = || {
        text!(
            "the observer's log ",
            log,
            " does not hold the exit events of the receipt's cases in their order within one run \
             of the role"
        )
    };
    if pairs.any(|pair| pair[0].exit >= pair[1].exit || split(pair)) {
        return Some(disordered());
    }
    // The exit event of the case the receipt records before the one at hand.
    let mut before = None;
    for place in places {
        let earlier = before.replace(place.exit);
        let Some((started, start)) = place.start else {
            // The lane appends a case's start event ahead of the case and records it, so a case
            // whose recorded start the log does not hold among its start events of the case, a
            // null or an absent one among them, is of no run that the log shows.
            return Some(text!(
                str_of(place.case),
                " records as its start none of the start events the observer's log ",
                log,
                " holds for the case"
            ));
        };
        // The lane appends a case's start event ahead of its exit event, so a start event that
        // the log holds behind the exit event is another run's, whatever its clock reads.
        if started >= place.exit {
            return Some(text!(
                str_of(place.case),
                " records a start event that the observer's log ",
                log,
                " holds behind the exit event the case records"
            ));
        }
        // One run of the role runs its cases one behind the other, so a start event that the
        // log holds ahead of the exit event of the case before it overlaps that case.
        if spelled && earlier.is_some_and(|earlier| started <= earlier) {
            return Some(text!(
                str_of(place.case),
                " records a start event that the observer's log ",
                log,
                " holds ahead of the exit event of the case recorded before it"
            ));
        }
        let again = |(at, event): (usize, &Value)| {
            let within = started < at && at < place.exit;
            within && equal(member(event, "case"), place.case) && !same(event, start)
        };
        let between = if ended(started, place.exit) {
            "an end event of the role"
        } else if events.of("start", true).any(again) {
            "another start event of the case"
        } else {
            continue;
        };
        return Some(text!(
            str_of(place.case),
            " records a start event and an exit event that are not of one run of the role: the \
             observer's log ",
            log,
            " holds ",
            between,
            " between the two"
        ));
    }
    // One run of the role appends one start event of a case, so between two recorded exit
    // events a start event of the second case that is not the one it records is another run's.
    let restarted = |pair: &[Placed]| {
        let Some((_, start)) = pair[1].start else {
            return false;
        };
        events.of("start", true).any(|(at, event)| {
            let between = pair[0].exit < at && at < pair[1].exit;
            between && equal(member(event, "case"), pair[1].case) && !same(event, start)
        })
    };
    if places.windows(2).any(restarted) {
        return Some(disordered());
    }
    let mut starts = events.of("start", true);
    if starts.any(|(started, _)| exit < started && started < at) {
        return Some(text!(
            "the observer's log ",
            log,
            " holds a start event of the role between its last case's exit event and its end event"
        ));
    }
    // The lane writes the ordinal of the role's last exit event into its `end` event, so an
    // `end` event whose `last_exit` is another ordinal than that exit event's, or none, is not
    // credited as this run's.
    let last = events.of("exit", true).find(|(place, _)| *place == exit);
    let last = last.map(|(_, event)| event);
    let ordinal = last.map(|event| member(event, "ordinal"));
    let named = matches!(
        (member(end, LAST_EXIT), ordinal),
        (Value::Integer(link), Some(Value::Integer(ordinal))) if link == ordinal
    );
    if !named {
        return Some(text!(
            "the observer's log ",
            log,
            " holds an end event of the role behind its last case's exit event that does not name \
             that exit event"
        ));
    }
    // The observer numbers each event it appends, so another exit event of the role under that
    // ordinal is of another log or of another attempt, and the link names neither of the two.
    let shared = |(_, event): (usize, &Value)| {
        let numbered = ordinal.is_some_and(|ordinal| equal(member(event, "ordinal"), ordinal));
        numbered && last.is_some_and(|last| !copied(event, last))
    };
    if events.of("exit", true).any(shared) {
        return Some(text!(
            "the observer's log ",
            log,
            " holds, under the ordinal of the role's last exit event, another exit event of the \
             role that does not equal it"
        ));
    }
    let status = member(end, "status");
    if matches!(status, Value::Integer(held) if *held == Integer::from(0_u64)) {
        return None;
    }
    Some(text!(
        "the role ended with the status ",
        repr(status),
        ", not 0, by its end event in the observer's log ",
        log
    ))
}

/// The one event of `observed` that carries the name `record`, with its place, where exactly one
/// does and its `detail` equals `digest`, and none otherwise.
fn placed<'e>(
    observed: &[(usize, &'e Value)],
    record: &str,
    digest: &Value,
) -> Option<(usize, &'e Value)> {
    let mut named = observed.iter().filter(
        |(_, event)| matches!(member(event, "name"), Value::String(held) if *held == record),
    );
    match (named.next(), named.next()) {
        (Some(only), None) if equal(member(only.1, "detail"), digest) => Some(*only),
        _ => None,
    }
}

/// The first defect of a release among the three checks of item 9 of [`defect`], without the
/// case's name and its opening words, and the word of the run that the receipt's directory
/// holds where the release is of the receipt's own run.
/// `run` is the receipt's own directory and `log` the log's path as a reason writes it.
/// `printed` holds the observations the case's two transcripts state, as [`told`] returns them,
/// each of the two names once. `start` and `end` are the start event and the exit event the
/// case records, which the log holds in every member, so the word of each is the word the lane
/// appended. `logged` holds the log's one observation of each name of [`RELEASED_RECORDS`], in
/// their order, and `entry` is the case's entry.
fn own_run(
    run: &Path,
    log: &str,
    printed: &[(&str, String, String)],
    [start, end]: [&Value; 2],
    logged: &[&Value],
    entry: &Object,
) -> Result<Value, Text> {
    let names = RELEASED_RECORDS.map(|record| Text::from(record).repr());
    // `printed` holds each stream's lines in the stream's order, standard output's first.
    let line = |record: &str| printed.iter().position(|(_, name, _)| name == record);
    if let [Some(selected), Some(released)] = RELEASED_RECORDS.map(line)
        && released < selected
        && printed[released].0 == printed[selected].0
    {
        return Err(text!(
            "the case's ",
            printed[released].0,
            " transcript prints the observation ",
            names[1],
            " ahead of the observation ",
            names[0]
        ));
    }
    let mut held = vec![(Text::from("start event"), start)];
    for (name, event) in names.iter().zip(logged) {
        held.push((text!("observation ", name), *event));
    }
    held.push((Text::from("exit event"), end));
    let word = unworded(run, log, &held)?;
    // The events of the entry that the order judge reads, by the name it finds each under.
    let (observed, others) = chain_events(entry);
    for ((record, name), event) in RELEASED_RECORDS.iter().zip(&names).zip(logged) {
        let named =
            |held: &&Value| matches!(chain_name(held), Value::String(found) if *found == *record);
        let mut copies = observed.iter().filter(named);
        let same = match (copies.next(), copies.next()) {
            (Some(only), None) => copied(only, event) && !others.iter().flatten().any(named),
            _ => false,
        };
        if !same {
            return Err(text!(
                "the case's entry does not hold one event named ",
                name,
                " among its observed, killed and ready events, under observed and equal in every \
                 member to the one the observer's log ",
                log,
                " holds"
            ));
        }
    }
    Ok(word)
}

/// The first defect of item 10 of [`defect`], and none where no entry of the role offers the
/// order judge an event of a release's name that the run did not log. `cases` are the recorded
/// cases of a receipt of which one is a release, `events` holds the log's events of the
/// receipt's role, and `word` is the word of the run that the receipt's directory holds, as
/// [`own_run`] read it for that release.
fn offered(events: &Events, cases: &[Value], word: &Value) -> Option<Text> {
    cases.iter().find_map(|case| {
        let id = member(case, "id");
        let (observed, others) = chain_events(shape::object(case).ok()?);
        // The log's observations of this entry's case that equal `event` in every member.
        let logged = |event: &Value| {
            let mut own = events.of("observed", true);
            own.any(|(_, held)| equal(member(held, "case"), id) && equal(held, event))
        };
        let mut held = observed.iter().chain(others.into_iter().flatten());
        let record = held.find_map(|event| {
            let own = || logged(event) && equal(member(event, INVOCATION), word);
            release_name(event).filter(|_| !own())
        })?;
        Some(text!(
            str_of(id),
            " holds among its observed, killed and ready events one named ",
            Text::from(record).repr(),
            " that the observer's log ",
            &events.log,
            " does not hold as an observation of the case, equal in every member and with the \
             word of the receipt's directory, in a role that records a release"
        ))
    })
}

/// The events of `entry` that the order judge reads for a chain: the items of its `observed`
/// and, where each is truthy, its `killed` and its `ready`.
fn chain_events(entry: &Object) -> (&[Value], [Option<&Value>; 2]) {
    let observed: &[Value] = match entry.get("observed") {
        Some(Value::Array(events)) => events,
        _ => &[],
    };
    let others = ["killed", "ready"].map(|key| entry.get(key).filter(|event| truthy(event)));
    (observed, others)
}

/// The word of the run whose directory is `run`, where each of the events `held` holds it as
/// its `invocation`. `held` gives each event with the words a reason names it by, and `log`
/// is the log's path as a reason writes it.
///
/// # Errors
///
/// `unworded` returns the sentence of [`run_word`] for a directory that holds no word, and
/// otherwise the defect of the first of `held` whose `invocation` is another value than that
/// word, or none.
fn unworded(run: &Path, log: &str, held: &[(Text, &Value)]) -> Result<Value, Text> {
    let word = Value::String(Text::from(run_word(run)?));
    let carries = |event: &Value| equal(member(event, INVOCATION), &word);
    let Some((event, _)) = held.iter().find(|(_, event)| !carries(event)) else {
        return Ok(word);
    };
    Err(text!(
        "the ",
        event,
        " that the observer's log ",
        log,
        " holds for the case carries another word of its run than the receipt's directory, or \
         none"
    ))
}

/// The defect of a recorded kill against the word of its run, without the case's name, and
/// none where the kill is of the receipt's own run or of a lane that wrote no word. `start`,
/// `killed` and `end` are the start event, the kill and the exit event the case records. Where
/// one of the three holds a member `invocation`, or the directory `run` holds an entry of that
/// name, each of the three must hold the word of that directory, by [`unworded`]. A lane that
/// wrote no word leaves none in the four places, and its kill is not held here. The directory
/// holds no such entry only where the look at the name, which follows no link there, fails
/// because no entry stands at it. A look that fails otherwise shows neither, so the kill has a
/// defect that names the path and the look's error.
pub(super) fn kill_run(run: &Path, log: &str, [start, killed, end]: [&Value; 3]) -> Option<Text> {
    let held = [
        ("start event", start),
        ("kill", killed),
        ("exit event", end),
    ];
    let worded = |(_, event): &(&str, &Value)| {
        shape::object(event).is_ok_and(|event| event.get(INVOCATION).is_some())
    };
    let path = run.join(INVOCATION);
    let named = match fs::symlink_metadata(&path) {
        Ok(_) => true,
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => {
            let (at, cause) = (shown(&path), error.to_string());
            return Some(text!(
                "the receipt's directory cannot be searched for the word of its run at ",
                at,
                ": ",
                cause
            ));
        }
    };
    if !named && !held.iter().any(worded) {
        return None;
    }
    let held = held.map(|(words, event)| (Text::from(words), event));
    unworded(run, log, &held).err()
}

/// The name of [`RELEASED_RECORDS`] by which the order judge finds `event`, by [`chain_name`],
/// and none for an event that it finds by another name.
fn release_name(event: &Value) -> Option<&'static str> {
    RELEASED_RECORDS
        .into_iter()
        .find(|record| matches!(chain_name(event), Value::String(found) if *found == *record))
}

/// What [`releases`] gives for the recorded case `case` of a receipt whose role the manifest
/// declares as `role`, with the cases `declared`: the recorded `mappings.sha256` of a case that
/// is a release by its declaration, and none for every other case, one whose role, declared
/// case or entry does not stand among them.
///
/// # Errors
///
/// `release` returns the fault of [`releases`].
fn release<'e>(
    role: Option<&Object>,
    declared: &[Value],
    case: &'e Value,
) -> Result<Option<&'e Value>, Text> {
    let id = member(case, "id");
    let declared = declared.iter().find(|held| equal(member(held, "id"), id));
    let declared = declared.and_then(|held| shape::object(held).ok());
    match (role, declared, shape::object(case).ok()) {
        (Some(role), Some(declared), Some(entry)) => releases(role, declared, entry),
        _ => Ok(None),
    }
}

/// The name by which the order judge finds `event` for an entry of a chain: its `name` where
/// that member is truthy, and its `kind` otherwise.
fn chain_name(event: &Value) -> &Value {
    match member(event, "name") {
        name if truthy(name) => name,
        _ => member(event, "kind"),
    }
}

/// The events of the recorded case `case` that the order judge reads, in its order: the items
/// of its `observed` and then its `killed` and its `ready`, each where it is truthy, and each
/// with the member of the entry it stands under.
fn chained(case: &Value) -> impl Iterator<Item = (&'static str, &Value)> {
    let observed: &[Value] = match member(case, "observed") {
        Value::Array(observed) => observed,
        _ => &[],
    };
    let observed = observed.iter().map(|event| ("observed", event));
    let marked = ["killed", "ready"].map(|key| (key, member(case, key)));
    observed.chain(marked).filter(|(_, event)| truthy(event))
}

/// The word of the run whose directory is `run`: the text of the file [`INVOCATION`] there,
/// without its line feed. The file's accepted form is this and no other: UTF-8, at most
/// [`WORD_BYTES`] bytes with its last, which is one line feed, and ahead of that line feed a
/// text that is not empty and holds no line feed and no carriage return.
///
/// # Errors
///
/// `run_word` returns the sentence of a directory that holds no word of its run: by its cause,
/// a file that does not open as a regular file or cannot be read, and a file of another form
/// than the accepted one.
fn run_word(run: &Path) -> Result<String, Text> {
    let path = run.join(INVOCATION);
    let none = |cause: String| {
        let at = shown(&path);
        text!(
            "the receipt's directory holds no word of its run at ",
            at,
            ": ",
            cause
        )
    };
    let file = regular(&path).map_err(none)?;
    let mut bytes = Vec::new();
    let read = file.take(past(WORD_BYTES)).read_to_end(&mut bytes);
    read.map_err(|error| none(error.to_string()))?;
    let line = String::from_utf8(bytes).ok();
    let line = line.filter(|line| line.len() <= WORD_BYTES);
    let word = line.as_deref().and_then(|line| line.strip_suffix('\n'));
    match word {
        Some(word) if !word.is_empty() && !word.contains(['\n', '\r']) => Ok(word.to_owned()),
        _ => Err(none(format!(
            "the file is no one line of text within {WORD_BYTES} bytes"
        ))),
    }
}

/// The observation a line of a transcript states, as the lane's relay reads it: for a line that
/// starts with `observe: `, the rest split at its first space into the event's `name` and its
/// `detail`, and a rest without a space as the whole `name` with an empty `detail`. Every other
/// line states none.
pub(super) fn observation(line: &str) -> Option<(&str, &str)> {
    let observed = line.strip_prefix("observe: ")?;
    Some(observed.split_once(' ').unwrap_or((observed, "")))
}

/// What the two opened transcripts of the case `name` print against what its entry `entry`
/// records, as item 3 of [`defect`] states it: its stream's word, the name and the detail of each
/// observation the transcripts state, standard output's first and each stream's in its lines'
/// order, where they print what the entry records. `opened`
/// holds each stream's word, path and file, standard output first, and `held` the role the
/// manifest declares for the receipt, with its cases.
///
/// The observations are read as the lane's relay reads them from the same two files: from each
/// stream apart, up to its last line feed, with each invalid UTF-8 sequence replaced, split by
/// [`Text::splitlines`], and each line by [`observation`].
///
/// # Errors
///
/// `told` returns the first defect of the transcripts, a transcript of more than `most` bytes
/// among them.
fn told<'s>(
    name: &Text,
    entry: Option<&Object>,
    held: &Held,
    opened: Vec<(&'s str, PathBuf, File)>,
    most: usize,
) -> Result<Vec<(&'s str, String, String)>, Text> {
    let mut output = Text::new();
    let mut printed = Vec::new();
    let (notice, mut noticed) = (Text::from(NOTICE_END), None);
    for (at, (stream, path, file)) in opened.into_iter().enumerate() {
        let mut bytes = Vec::new();
        if let Err(error) = file.take(past(most)).read_to_end(&mut bytes) {
            let (at, cause) = (shown(&path), error.to_string());
            return Err(text!(
                name,
                " has a ",
                stream,
                " transcript at ",
                at,
                " that cannot be read: ",
                cause
            ));
        }
        if bytes.len() > most {
            let (at, long) = (shown(&path), format!(" that is longer than {most} bytes"));
            return Err(text!(name, " has a ", stream, " transcript at ", at, long));
        }
        if at > 0 {
            output.push_str("\n");
        }
        let complete = bytes.iter().rposition(|&byte| byte == b'\n');
        let complete = complete.map_or(&bytes[..0], |last| &bytes[..=last]);
        let complete = Text::from(String::from_utf8_lossy(complete).into_owned());
        for line in complete.splitlines() {
            if let Some((observed, detail)) = line.to_str().and_then(observation) {
                printed.push((stream, observed.to_owned(), detail.to_owned()));
            }
        }
        let decoded = newlines(String::from_utf8_lossy(&bytes).into_owned());
        let decoded = Text::from(decoded).strip();
        let lines = decoded.splitlines();
        if noticed.is_none() && lines.iter().any(|line| line.ends_with(&notice)) {
            noticed = Some(stream);
        }
        output.push_text(&decoded);
    }
    // The lane withholds its kill of a case whose output holds a custody notice at its look
    // ahead of the kill. Each line of a killed case's transcripts was written before the case
    // ended, so a notice there says that the case had parked when the kill reached it.
    if let Some(stream) = noticed.filter(|_| truthy(keyed(entry, "killed"))) {
        return Err(text!(
            name,
            " records a kill where its ",
            stream,
            " transcript holds a custody notice"
        ));
    }
    let prefix = Text::from("test result:");
    let lines = output.splitlines().into_iter();
    let lines = lines.filter(|line| line.starts_with(&prefix));
    let printed_summary = Value::Array(lines.map(Value::String).collect());
    let summary = keyed(entry, "summary");
    if !equal(summary, &printed_summary) {
        let (summary, printed) = (repr(summary), repr(&printed_summary));
        return Err(text!(
            name,
            " records the summary ",
            summary,
            " where its transcripts print ",
            printed
        ));
    }
    // The lane's writer reads `closed` out of this text: the role's closing line where the text
    // holds it, and null otherwise. The pass refuses a truthy `closed`, the receipt's own word.
    let worked = match keyed(held.role, "closing") {
        closing @ Value::String(line) if !line.is_empty() && output.contains(line) => closing,
        _ => &Value::Null,
    };
    let closed = keyed(entry, "closed");
    if !equal(closed, worked) {
        let (closed, worked) = (repr(closed), repr(worked));
        return Err(text!(
            name,
            " records ",
            closed,
            " as its closing line where its transcripts give ",
            worked
        ));
    }
    let id = keyed(entry, "id");
    let mut declared = held.declared.iter();
    let Some(case) = declared.find(|case| equal(member(case, "id"), id)) else {
        return Err(text!(
            name,
            " is no case the manifest declares for its role"
        ));
    };
    let counts = shape::object(keyed(entry, "witness_counts")).ok();
    let witnesses = iterated(member(case, "witnesses")).unwrap_or_default();
    let defect = witnesses.iter().find_map(|witness| {
        let Ok(witness) = shape::string(witness) else {
            return Some(text!(name, " has a declared witness that is no text"));
        };
        let seen = count(&output, witness);
        let recorded = counts.and_then(|counts| counts.get_text(witness));
        let recorded = recorded.unwrap_or(&Value::Null);
        if equal(recorded, &Value::Integer(Integer::from(seen))) {
            return None;
        }
        let (recorded, witness) = (repr(recorded), witness.repr());
        Some(text!(
            name,
            " records ",
            recorded,
            " of the witness ",
            witness,
            " where its transcripts hold ",
            seen
        ))
    });
    defect.map_or(Ok(printed), Err)
}

/// The count of `needle` in `text` without overlap, as the lane's writer counts a declared witness
/// in a case's output: an empty needle stands ahead of each code point and at the end.
pub(super) fn count(text: &Text, needle: &Text) -> usize {
    if needle.is_empty() {
        return text.code_points().count() + 1;
    }
    let (haystack, needle) = (text.as_bytes(), needle.as_bytes());
    let (mut seen, mut at) = (0, 0);
    while let Some(found) = haystack[at..]
        .windows(needle.len())
        .position(|window| window == needle)
    {
        seen += 1;
        at += found + needle.len();
    }
    seen
}

/// The member `key` of the event or of the case `event`, null where it holds none.
fn member<'a>(event: &'a Value, key: &str) -> &'a Value {
    keyed(shape::object(event).ok(), key)
}

/// `events` reads the observer's log of the episode `section` names, from the run directory `run`,
/// and keeps every event it holds under the section's `episode` and `profile`, of any role and
/// of any kind, each with the place of its line among the log's
/// nonblank lines and whether a line feed ends that line.
/// Every nonblank line is parsed, whatever it holds. A line that is a JSON document other
/// than an object is no event. A line ends at a line feed, at a carriage return with a line feed
/// behind it or at a lone carriage return, and a line that no line feed ends, one that a lone
/// carriage return ends among them, holds no event of kind `end`, by [`Events::of`]: the lane's
/// observer ends each
/// line with a line feed, so an append that failed within its line leaves a line with none.
///
/// # Errors
///
/// `events` returns the sentence of an `episode` that names no log, and of a log that does not open
/// as a regular file, cannot be read, holds more than `most` bytes, is not UTF-8 or holds a nonblank
/// line that is no JSON document
/// or that repeats a member of an object, whatever its kind.
fn events(run: &Path, section: Option<&Object>, most: usize) -> Result<Events, Text> {
    let named = |key: &str| keyed(section, key);
    let episode = named("episode");
    let name = match episode {
        Value::String(name) if is_episode_name(name) => name,
        _ => {
            let episode = repr(episode);
            return Err(text!(
                "the receipt's episode ",
                episode,
                " names no observer log"
            ));
        }
    };
    let path = run.join("..").join(OBSERVER).join(format!("{name}.jsonl"));
    let log = shown(&path);
    let unread = |cause: String| text!("the observer's log ", log, " cannot be read: ", cause);
    let mut bytes = Vec::new();
    let file = regular(&path).map_err(unread)?;
    let read = file.take(past(most)).read_to_end(&mut bytes);
    read.map_err(|error| unread(error.to_string()))?;
    if bytes.len() > most {
        let long = format!(" is longer than {most} bytes");
        return Err(text!("the observer's log ", log, long));
    }
    let lines = String::from_utf8(bytes).map_err(|error| unread(error.to_string()))?;
    let scope = [("episode", episode), ("profile", named("profile"))];
    let mut held = Vec::new();
    // A line ends at a line feed, alone or behind a carriage return, or at a lone carriage
    // return. `fed` is the line that a line feed ends, which alone can hold an `end` event.
    let lines = lines.replace("\r\n", "\n");
    let lines = lines.split_inclusive(['\n', '\r']);
    let lines = lines.filter(|line| !strip_str(line).is_empty());
    for (at, line) in lines.enumerate() {
        let fed = line.strip_suffix('\n');
        let whole = fed.or(line.strip_suffix('\r'));
        let parsed = json::parse_unique(whole.unwrap_or(line));
        let event = parsed.map_err(|error| unread(error.to_string()))?;
        let scoped = |members: &Object| {
            let same = |(key, value): &(&str, &Value)| equal(keyed(Some(members), key), value);
            scope.iter().all(same)
        };
        if shape::object(&event).is_ok_and(scoped) {
            held.push((at, fed.is_some(), event));
        }
    }
    Ok(Events {
        log,
        role: named("role").clone(),
        held,
    })
}

/// `regular` opens `path` for reading through the crate's opener,
/// [`open_regular`]: through any links and without waiting on a FIFO's writer, and
/// returns the file where it is a regular file. The opener looks the path up ahead of its open
/// and opens only what that lookup finds to be a regular file.
///
/// # Errors
///
/// `regular` returns a sentence for an entry that is no regular file, also where the open of
/// that entry would fail, and the text of the lookup's, the open's or the status read's error.
/// The opener gives one answer for every path that holds no entry, so for such a path `regular`
/// looks the path up once more and returns that lookup's error text, the kernel's own sentence
/// for a missing file, a path through an entry that is no directory, a chain of links that
/// ends nowhere and a NUL byte; where that second lookup finds an entry, the sentence is that
/// of a missing file, which the first lookup found.
pub(super) fn regular(path: &Path) -> Result<File, String> {
    match open_regular(path) {
        Ok(Opened::File(file)) => Ok(file),
        Ok(Opened::Other) => Err("the entry is no regular file".to_owned()),
        Ok(Opened::Absent) => {
            let missing = || io::Error::from_raw_os_error(libc::ENOENT);
            let lookup = fs::metadata(path).err();
            Err(lookup.unwrap_or_else(missing).to_string())
        }
        Err(error) => Err(error.error().to_string()),
    }
}

/// The count at which a read of a file of at most `most` bytes stops: one byte past `most`, so a
/// longer file shows by the count of bytes read.
fn past(most: usize) -> u64 {
    u64::try_from(most).unwrap_or(u64::MAX).saturating_add(1)
}

/// The path as a reason writes it, between apostrophes by [`Text::repr`].
fn shown(path: &Path) -> String {
    Text::from_os(path.as_os_str()).repr()
}
