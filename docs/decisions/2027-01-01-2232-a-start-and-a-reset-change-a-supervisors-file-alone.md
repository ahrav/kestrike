# 2027-01-01. A start and a reset change a file under `supervisor` or `open` only where it is a supervisor's: the open file is told exactly, the record by its first line

A supervisor's start (`Record::open` in `crates/kestrike/src/bind/supervise/record.rs`) and a reset
(`reset_files` there) each read the first bytes of the file under the record's name, `supervisor`, and
under the open file's name, `open`, and turn back over a file that is not a supervisor's. The start
turns back ahead of its first child and has made and changed nothing. The reset turns back ahead of
its first removal and has removed and emptied nothing. Each judges the two files as they stand then
and not again: a file that is laid under the open file's name behind that is replaced at the child's
next open line. The invariant is RECORD-TOLD of that module: a supervisor appends to its own record
alone, and neither its start nor a reset changes another file under either name.

**The open file, exactly.** A file under `open` is a supervisor's where it holds no byte, or where it
begins with the open line's tag, is no longer than the longest line the shell takes and its line feed,
holds one line feed, and that line feed is its last byte. Every other file is turned back, a tagged
line that no line feed ends and a longer file among them.

**The record, by its first line.** The first line is the bytes of the read, 96 at most, up to their
first line feed, or all of them where they hold none. A record's line is one of the six kinds and
then, each behind one space, `volume=` with a name and `incarnation=` and `at_us=` with decimal
digits, and a space behind the last. A file under `supervisor` is a supervisor's where:

- it holds no byte;
- its first byte is zero;
- no line feed ends its first line, and the line is a beginning of a record's line;
- its first line ends in carriage returns, and what stands ahead of them is such a beginning, also
  none; or
- a line feed ends its first line with no carriage return ahead, and the line holds the kind and the
  three fields whole, each with its value, and the space behind the last.

Every other file is turned back, a text that opens with a blank line and a beginning that a line feed
alone closes among them.

Reason: the two files are written differently, so one rule can be exact and the other cannot.

- The open file is replaced whole, by a staged rename with its sync, and a reset leaves it with no
  byte. A true open file has those two forms and no other, so an exact rule turns back no true one.
- The record is appended to with no sync. A write that was cut leaves a part of a line. The next line
  closes that part by a carriage return and a line feed, and a close that was cut leaves its carriage
  return. A reset leaves no byte, or the close alone where the record ended in a part. Behind a loss of
  power the first bytes can read as zeros. A true record that the rule turned back would keep its
  supervisor from starting until an operator came, so the rule takes each of those forms and errs to
  the side of taking a file.
- No true record opens with a beginning that a line feed alone closes. A line goes out in one write
  that ends in the line's one line feed, and the only other line feed of a write is the close's, behind
  its carriage return. So a line feed with no carriage return ahead stands behind a whole line, which
  holds the three fields and the space behind the last. Turning the other first lines back refuses no
  true record.

What the record's rule still takes of another maker, appends to at a start and empties at a reset:

- a file whose first line holds a kind and the three fields in their forms;
- a file whose read holds no line feed and is a beginning of such a line, one or two letters that
  begin a kind among them;
- a file whose first line is such a beginning, also none, and then carriage returns, as a text whose
  lines end in a carriage return and a line feed is where it opens with a blank line;
- a file whose first byte is zero.

What an operator sees and does. `supervise` ends at status 1 with a line that holds
`is no file of a supervisor by its first line` and names the entry, and the unit starts it again each
second while the file stands. `reset` ends at status 1 with the same words for the entry. The operator
stops the unit, moves the file to a path outside the state directory, keeps it, and starts the unit,
or runs `reset` again. The state directory's other names are the owner's, so the file does not stay
in it. `docs/runbooks/failover/RB-activation.md` states the act in its paragraph on a lab start that
ends with status 1.

Two reads changed with the rule. The read of the first bytes goes on to its bound or to the file's
end, since one read may return fewer bytes than stand. A fault of the open file's read at a start
names the entry `open`, with the error's kind kept.

Not shown: no case makes a read return short or fail, since that needs a seam that nothing else
wants. No loss of power was made. The cases run over files of the test host's file system. A file of
another maker that opens in one of the four ways of the list above is not told from a record.

Rejected:

- An exact rule for the record, as a whole first line. It turns back a record whose first write was
  cut and one that reads as zeros behind a loss of power, and that supervisor does not start.
- A rule for the open file that takes a tagged line with no line feed, or that judges the bytes of its
  read alone. Neither form is written by a supervisor, and the second takes a longer file whose line
  feed is the read's last byte.
