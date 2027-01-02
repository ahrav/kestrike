# 2027-01-01. A start and a reset change a file under `supervisor` or `open` only where this build recognizes its form: the open file is told exactly, the record by a first line that the writer can have written

A supervisor's start (`Record::open` in `crates/kestrike/src/bind/supervise/record.rs`) and a reset
(`reset_files` there) each read the first bytes of the file under the record's name, `supervisor`, and
under the open file's name, `open`, and turn back over a file that this build does not recognize. The
start turns back ahead of its first child and has made and changed nothing. The reset turns back ahead
of its first removal: nothing of the store is removed and neither file is emptied. The command `reset`
takes the owner lock first, and that lock's sweep can have removed a staging entry of the state
directory by then, which a line of `reset` names. Each judges the two files as they stand then and not
again: a file that is laid under the open file's name behind that is replaced at the child's next open
line. The invariant is RECORD-TOLD of that module: a supervisor appends to its own record alone, and
neither its start nor a reset changes a file under either name that has not that file's form.

The rule is a check of a file's form and no proof of who wrote it. A file of another maker that has
the form is taken. A file that has not the form is turned back and kept, whoever wrote it.

**What this narrows.** Three entries of `docs/DECISIONS.md`, none of which is changed in its place:

- The entry of 2026-12-29 that opens "A supervisor's `start` line states, in one field,
  `executable-sha256=`" says that "the record is what an operator reads of a supervisor and nothing of
  it is read back into a start". A start now reads the first bytes of its record and of the open file,
  and is turned down by the form of the file under either name. It still reads no history of the
  record: what the first line's fields hold is judged for its form and kept by nothing, and no start,
  end, label or time of an earlier line decides what a start does. The module texts of
  `crates/kestrike/src/bind/supervise/mod.rs` and of `record.rs` say it in the same words.
- The entry of 2026-12-25 that opens "A reset of a lab cycle empties the supervisor's record and the
  open file in place and removes neither" says what a reset empties. A reset now empties each of the
  two files only where the file has its form, and turns back ahead of its first removal where one of
  them has not.
- The entry of 2026-12-27 that opens "The reader of the supervisor's record takes every whole `end`
  line whose `label=` word has the form of a label's word" holds the clause "`status` prints such an
  end under its word, and the supervisor reads its record into no start and no backoff." The clause
  is NOT KEPT in one case: a start reads the first bytes of its record, 96 at the most, and starts no
  child where the first line has not a record's form. In every other case it is kept: over a record
  whose first line has the form, no line of the record, an `end` line under an unknown label among
  them, is read into a start or into a backoff. `docs/runbooks/failover/RB-activation.md` repeats the
  clause where it describes `status`, and names that case beside it.

**The open file, exactly.** A file under `open` is recognized where it holds no byte, or where it
begins with the open line's tag, is no longer than the longest line the shell takes and its line feed,
holds one line feed, and that line feed is its last byte. Every other file is turned back, a tagged
line that no line feed ends and a longer file among them.

**The record, by its first line.** The first line is the bytes of the read, 96 at most, up to their
first line feed, or all of them where they hold none. A record's line is one of the six kinds and
then, each behind one space, the three fields as the writer prints them, and a space behind the last:
`volume=` with a volume's name, which is `vol-` and 1 to 17 lowercase hexadecimal digits;
`incarnation=` with a number above zero; and `at_us=` with a number. Each number stands in the digits
that print it, with no sign and no zero ahead of another digit, and fits 64 bits. One function reads
the three fields, `head` of `record.rs`, for this rule and for the record's reader
(`crates/kestrike/src/bind/supervise/reader.rs`), so the rule holds no grammar of its own. A file under
`supervisor` is recognized where:

- it holds no byte;
- its first byte is zero;
- no line feed ends its first line, and a line of the writer begins with it;
- its first line ends in carriage returns, and a line of the writer begins with what stands ahead of
  them, which can be nothing; or
- a line feed ends its first line with no carriage return ahead, and the line holds the kind and the
  three fields whole, each with its value, and the space behind the last.

A line of the writer begins with a part where the part's first word is a kind, or begins a kind and no
space stands behind it; each field that a space closes reads whole; and the part ends in a beginning
of the next field: of the field's name, or the name and a beginning of a value. A beginning of a
volume's name is a beginning of `vol-` or a name itself. A beginning of a number is such a number
itself. The rule judges a part by the same function, over the line that completes the part by the
least value of each field.

Every other file is turned back. Among them: a text that opens with a blank line; a beginning that a
line feed alone closes; a whole line whose volume is no volume's name, whose incarnation is zero or
whose number is past 64 bits or carries a sign or a zero ahead; and `start volume=` with a hundred
letters, which no line of the writer begins with.

Reason: the two files are written differently, so one rule can be exact and the other cannot.

- The open file is replaced whole, by a staged rename with its sync, and a reset leaves it with no
  byte. A true open file has those two forms and no other, so an exact rule turns back no true one.
- The record is appended to with no sync. A write that was cut leaves a part of a line. The next line
  closes that part by a carriage return and a line feed, and a close that was cut leaves its carriage
  return. A reset leaves no byte, or the close alone where the record ended in a part. Behind a loss of
  power the first bytes can read as zeros. A true record that the rule turned back would keep its
  supervisor from starting until an operator came, so the rule takes each of those forms.
- What a cut write can leave is shown for a file that ends early, in a part of a line, and not for
  every state that a loss of power can leave: the cases make no loss of power, and a file system can
  hand back other bytes than a short file or zeros. A record that is damaged in another way, as one
  whose first line holds bytes of another file, has not the form. A start and a reset turn it back
  and keep it, and its operator takes the runbook's road for a refused file.
- No true record opens with a beginning that a line feed alone closes. A line goes out in one write
  that ends in the line's one line feed, and the only other line feed of a write is the close's, behind
  its carriage return. So a line feed with no carriage return ahead stands behind a whole line, which
  holds the three fields and the space behind the last. Turning the other first lines back refuses no
  true record.
- The writer prints a `VolumeId`, an `Incarnation` and a `u64`, so a first line with another value in
  one of the three fields is no line of the writer, and neither is a part that no such line begins
  with. Holding the values by the reader's function adds no second copy of the name's form or of a
  number's.

What the record's rule still takes of another maker, appends to at a start and empties at a reset, is
a file that opens as a record of the writer can:

- a file whose first line holds a kind and the three fields, with a volume's name, an incarnation and
  a time as the writer prints them;
- a file whose read holds no line feed and is a beginning of such a line, one or two letters that
  begin a kind among them;
- a file whose first line is such a beginning, which can be nothing, and then carriage returns, as a
  text whose lines end in a carriage return and a line feed is where it opens with a blank line;
- a file whose first byte is zero.

**The writers that the rule recognizes.** The rule takes what the writer of `record.rs` writes as
each commit on the main branch's own chain holds it: a part of a line is closed by a carriage return
and a line feed. The library of an earlier side commit, ahead of the commit of 2026-12-25 "bind: the
record closes a part of a line so that a reader can tell it", closed a part by a line feed alone. No
commit of the main branch's own chain holds that form: the first one that holds the close of a part
holds the carriage return with it. A record of such a library whose first write was cut, as `st` and a
line feed, is not recognized. A start and a reset turn it back, and it is kept and never emptied: its
operator acts on it as the runbook states, and moves it away only behind the read of the last
child's end.

**What the record's readers count.** The reader takes the three fields of every line by the same
function. Before this decision it read the two numbers by `str::parse`, which takes a sign and zeros
ahead of a digit: a line with `incarnation=01` or `at_us=+5` counted for `status`, for `launch` and for
a starter's check (`read`, `runs` and `newest_run` of `reader.rs`). It counts for none of them now. The
reader holds a kind's own numbers to the same form, by `canonical_number` as well: the process ID and
the start tick of a `start` line, and the number behind `exit=` or `signal=` of an `end` line, which
the writer prints from a `u32`, a `u64` and the wait's number, zero or above on Linux. A line with
`pid=+9` or `exit=+0` counted before and counts for no reader now. No
build writes such a line, since the writer prints each number by its digits alone. At the tree ahead
of this change, a search of `crates/` and `docs/` for `at_us=0` or `incarnation=0` ahead of a digit,
and for a `+` behind either name, found no line, and the same search for `pid=`, `started=`, `exit=`
and `signal=` found one, a case of another file's format; the cases of this change hold the first of
a record. Every
standing sentence on what the readers take stands as it stood: a line counts only where it reads as
the writer writes it (WHOLE-LINES-ONLY of `reader.rs`).

What each reader says of such a line, as one case holds it
(`a_line_whose_number_carries_a_zero_ahead_or_a_sign_counts_for_none_of_the_record_s_readers`):

- A start and a reset, over such a line as the record's first: each ends at status 1 with the line
  that names the entry, where the number is one of the three fields'. Their rule ends at the three
  fields, so they take a record whose first line holds those as the writer prints them and a sign in
  a number of its own, as `pid=+9`; the readers then pass over that line.
- `status`: it prints the newest start and end among the lines that read, and `no start` or `no end`
  where none reads. It says nothing of a line that it passed over.
- `launch`: it names the newest start among the lines that read, and where none reads its line states
  `unread` with `no complete start stands in the part of the record that the word examined`.
- A starter's check: a whole `start` line that is no child ends the child ahead of it, so the record
  has no newest child, and a kill finds no child.

The readers do not read a `start` line's own numbers in one way, and this decision leaves that as it
stood. `status` and `launch` take a start by `started` of `reader.rs`, which holds the process ID to
the digits that print it and does not read the start tick. `kill`, and with it `start` and
`supervised-restart`, take a child by `begun` there, which holds the tick to `none` or to a number in
the digits that print it as well. So over a `start` line that is whole but for `started=+9`:

- `status` prints that start as the newest start.
- `launch` names that start, with the digest that its line states.
- `kill` reads the line as no child. A whole `start` line that is no child ends the child ahead of
  it, so the record has no newest child, and `kill` sends nothing.

Over `pid=+9` none of the three takes the line. One row of the case holds a start whose tick alone
is signed, and a reader that took the sign there would give `kill` a child.

`status`, `launch` and the starter's check say nothing of the line itself, and this decision does not
change that. They pass over every line that does not read as the writer writes it: a part that a cut
write left, a line of a kind that a later build added, and now a line whose number the writer does not
print. A word for this one cause would be a second rule beside that one, and a count of every line
passed over changes the form of what `status` prints, which the runbooks' word tables hold; that is a
change of its own. So a record that a person mended by hand reads by its other lines, and a mended
line reads as absent with no word: the operator compares what `status` prints with the record's own
last lines.

What an operator sees and does. `supervise` ends at status 1 with a line that holds
`is no file of a supervisor by its first line` and names the entry, and the unit starts it again each
second while the file stands. `reset` ends at status 1 with the same words for the entry. A `reset`
stops and holds no unit, so the unit can run beside it or start again behind it. Behind either line
the acts have one order, and the file stays under its name through the first two:

1. The operator reads the unit's three values, its file state, its state and its main process, and
   keeps them, then stops the unit and masks it. Where the unit read `masked` already, another act
   holds it, a wave's release among them: this recovery sets no mask and takes none away, and at its
   end it hands the unit back to that mask's holder and starts nothing. A stop alone holds a unit
   until the next boot, which starts an enabled unit, and until another unit that wants it starts.
   The mask holds it against both and against a start by hand, across a boot, until the recovery's
   own unmask. The one known cause of a refused mask is a file at the unit's own name under
   `/etc/systemd/system`; this tree installs the unit's file nowhere, so where a host holds it was
   not read. While the file stands under its name, a `supervise` that is started all the same ends
   ahead of its first child.
2. The operator reads the last child's end, as the runbook's paragraph on the stop orders, and holds
   it to the start that ran in this boot by something other than the refused file. The last child is
   the last one that ran by the time the stop is shown: a supervisor that runs beside a `reset` can
   start its next child between the line and the stop, and the stop then ends that child. The line
   of a refused start shows that this start began no child and nothing of the child before it, and a
   pair of lines in a file that this build has just turned down proves nothing. Where the entry is
   `open`, the supervisor's record is another file, and `status` prints the end from it. Where the
   entry is `supervisor`, the record is the refused file, the runbook names no other witness, and
   the end is tied to no child.
3. Where the end is missing, was made by a signal, names another start, cannot be read or is tied to
   no child, the file stays under its name and the mask in its place. The operator neither starts
   the unit nor runs `reset`, and escalates.
4. Only behind an end that lets a start or a `reset` follow does the operator move the file, to a
   path that no `reset` and no act of the recovery removes, and keep it. The state directory's other
   names are the owner's, so the file does not stay in it behind that read. Only then comes the
   `reset`, or the unmask and the start, and behind the start the read that the unit runs its owner:
   an operator who unmasks and does not look can leave a shard with no owner.

A `status` that reads `No such file or directory` under a name that this recovery cleared does not
say that no supervisor ran over the directory, and the runbook says so beside that sentence. No run
of this change started, stopped or masked a unit: the order is stated from the unit file, which
restarts an ended supervisor a second later with no limit of starts, stays down behind the statuses
2 and 9 alone and is wanted by `multi-user.target` where it is enabled.
`docs/runbooks/failover/RB-activation.md` states the act in its paragraph on a lab start that ends
with status 1.

Two reads changed with the rule. The read of the first bytes goes on to its bound or to the file's
end, since one read may return fewer bytes than stand; it is the one bounded read that the boot mark's
admission makes as well (`first_bytes` of `crates/kestrike/src/bind/behind_open.rs`). A fault of the
open file's read at a start names the entry `open`, with the error's kind kept, and one case makes that
read fail.

Not shown: no case makes a read return short, since that needs a seam that nothing else wants. No
loss of power was made. The cases run over files of the test host's file system. A file of another
maker that opens in one of the four ways of the list above is not told from a record.

Rejected:

- An exact rule for the record, as a whole first line. It turns back a record whose first write was
  cut and one that reads as zeros behind a loss of power, and that supervisor does not start.
- A rule for the open file that takes a tagged line with no line feed, or that judges the bytes of its
  read alone. Neither form is written by a supervisor, and the second takes a longer file whose line
  feed is the read's last byte.
- A rule that holds the name to no space and each number to digits. It takes
  `end volume=notes incarnation=1 at_us=5` and a line feed, which the record's reader refuses, so a
  start would append to that file and a reset would empty it.
- The reader's numbers as `str::parse` reads them, beside a rule of the part's own. That leaves two
  rules for one line: a whole first line with a zero ahead of a digit would pass, and its own
  beginning would not.
