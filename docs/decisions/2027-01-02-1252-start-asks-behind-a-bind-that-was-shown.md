# 2027-01-02. `start` of a lab build asks for the unit only behind a bind command that ended at status 0 and said that it bound

`kestrike-owner start --config FILE -- PROGRAM WORD...` of a lab build
(`crates/kestrike-aws/src/bin/kestrike-owner/exercise.rs`,
BIND-AHEAD-OF-THE-UNIT) runs PROGRAM once. It asks the supervisor's unit to
start only where PROGRAM ended at status 0 and said that it bound: one line
of the bytes read of its standard output, at most 65,536, is `bound` or opens
with `bound` and a space, as the binder's verdict of a bind does. Behind
status 0 and no such line the word ends at status 3, the status it has for a
bind command that ended at another status, behind one line on standard error
that says that a bind was NOT SHOWN. It asks for no unit and reads no record.
The line `bind status=N line=...` keeps its form and its first line for every
command.

Reason: a status is no witness of a bind. A command can end at status 0 and
bind nothing. The binder's answer of its version, its help text, its release
and its clearing of an older record do, and so does any other program that
ends well. The word took that status for a bind: it asked for the unit and
printed `bind status=0 line=...` over a line that speaks of no bind, and over
a record that already held a serving child it ended at 0. The owner's own
checks refuse a start over no mappings, so this opened no device that nobody
bound. What it broke is the word's own rule and every witness that is taken
from its line.

What the judgment reads: the bytes read of the command's standard output,
which the run of a bind command (`ran` of `kestrike::bind::supervise`) hands
back beside the first line, from one read of one run; `READ_BYTES` there is
their bound, the 65,536. Each line is compared by its bytes. A carriage return
ends no line and is no space. The last line, where no line feed ends it, is
the whole word `bound` only where the output ended inside the bytes read: a
read of the full length can end inside a longer line.

Limits. NOT SHOWN says nothing of the device. A bind that stood can print its
line behind the bytes read; it is not shown then, and the volume is bound. The
word's caller goes on as behind any start that ends short, which can leave the
volume bound. A command that prints such a line and binds nothing is taken at
its word: the line is the command's own statement, and the word reads no
device and no mappings record. Status 3 has two causes now, and the line on
standard error says which.
