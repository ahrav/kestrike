# 2027-01-01. A release writes the override through the function's directory that it holds

A release holds the directory of each recorded device's PCI function open from
ahead of its last checks. It compared the address with that directory ahead of
each driver write, and wrote `driver_override` by the address. A function that
took the address between the two got the write. A bind's own rollback wrote
through the held directory already.

**Both write through the held directory now.** The write reaches the function
that was compared, or it fails with the error of the host. Behind the closing
read the release compares the address once more and answers `Changed` where
another function stands there. Reason: that read goes by the address, and a
function that shows the recorded driver and override would pass it. The record
then stays.

**The limit that stays.** The `bind` and `unbind` files of a driver take an
address, so a function that takes the address between the comparison and one of
those two writes still gets it, as the bind runbook says of a bind.

**The guards of the measuring cell compare the directory and not the path's
text.** They take an override at the function that stands at the recorded
address, by the address or through a held directory, and refuse one at any
other function. Both forms are taken, since the cell is laid over an older
commit too, whose release writes by the address.

**A start of the cell hands the reasons of a failed launch to its caller.** An
empty list is a refused open whose `OPEN` line was printed inside the limit.
Reason: a caller that read the exit alone could not tell such a start from one
that printed no line. The start that has to be refused as waiting behind a
refused planned handoff reads the list: it fails beside any reason, and its
caller looks for no line any more.
