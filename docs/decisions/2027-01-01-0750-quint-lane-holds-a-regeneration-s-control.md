# 2027-01-01. The Quint lane holds one failed replay as an outcome: the control of a regeneration

A replay case of the Quint runner's family `capture` may declare a violation
in one form: one replacement in its model, and as its property the
words `<trace>: the committed trace differs from the model's`, for a trace
that the replay declares. Each other replay that carries a replacement or
declares a violation is refused as before. The first such case is
`capture-replay-mutant-side-list-emptied`, the control of the record
`capture-trace-regeneration`.

Reason: the record said that a changed model fails its case, and no run
showed it. A test that had lost its comparison would have passed every case
that the record cites.

How: the `quint` that the runner puts ahead on a replay's `PATH` copies the
staged, changed model over the trace writer's copy and then starts the
selected Quint. It copies where the variable `KESTRIKE_CHANGED_MODEL` names
that model, at the writer's words, in a directory of a declared trace's name.
The runner sets the variable for its control and clears it for every other
replay. The program stays in the case's directory: somebody who calls it by
hand with the saved environment, the same words and a directory of that name
turns the copying on as well. The lane's judge passes the case at exit 101,
with one failed test, one panic, whose header names the case's test, and the
declared words as the whole line under that panic. The log also names the model
that ran: that `quint` reports the digest of each copy it lays, and the judge
holds the named trace's to the staged model. A replay of the committed model is
refused where its log holds such a report.

A result, a panic and such a report count by one rule: where they open a line,
or stand directly behind the `test <name> ... ` that libtest prints ahead of a
test's output. The same words elsewhere in a line count neither for a case nor
against it, and a line that opens two of them is refused. The control is
refused as well where a line ahead of its panic opens a panic's header and ends
ahead of the words ` panicked at `, as at a line break inside a thread's name:
what follows could read as a header of its own.

Refused: a second top for the writer through `KESTRIKE_REPLAY_TOOLS`. The
writer then records the changed text's digest, so a changed comment fails
the comparison in every trace. None of the family's eight mutants serves:
seven end Quint at `safety`, and one changes no trace.

Limit: the control shows the comparison of the one trace it names. The judge
tells libtest's lines and the panic hook's by their form alone, so it reads a
test that itself prints such lines in full as if they were theirs.
