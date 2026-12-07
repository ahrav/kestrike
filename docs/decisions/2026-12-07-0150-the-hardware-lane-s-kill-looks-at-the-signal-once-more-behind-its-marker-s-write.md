`Lane.kill` of `scripts/hardware-lane.py` looks at the lane's signal once
more, behind the write of the host's kill marker and ahead of the SIGKILL.
Where a signal stands there it removes the marker, records the stop as a
lane signal and closes the case as the poll's look at the signal closes it.
That look is the last one: a signal that comes behind it and ahead of the
SIGKILL's system call meets the kill, and no signal mask is put over the
two. Two cases of `scripts/test-hardware-lane.py` hold the two sides of
the look: a signal behind the marker's write closes the case and leaves no
marker, and a signal behind the look meets the kill and leaves the marker
standing. Reason: the poll that finds a role's kill point due looked at the
signal ahead of its kill check, and the marker's write, which can wait on
the custody directory's file system, lay between that look and the SIGKILL,
so a signal on record there was unread and its case was killed with a
marker that refuses the host. Every form of the kill has a last look. A
mask moves it from the flag's read to the mask's system call and holds a
later signal in the kernel while the case is killed, so the sender's signal
still stood ahead of the kill, and no receipt, marker or exit status
differs from the unmasked lane. What stays between the read and the system
call holds no call that waits. A mask would hold on the main thread alone,
so it would bring a rule for the relay thread of a case with a channel and
a dependence on what the interpreter does with handlers that are due, for
no outcome that differs.
