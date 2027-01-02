# 2027-01-02. The lane's exit traps remove only a directory that the run made

`scripts/rust-lane.sh` clears `LAB_DIR`, `QEMU_REFERENCE` and `QUINT_TOOLS` at its head, by `unset -n` and
`unset -v` as it clears `BASH_ENV`, and ends with status 2 and one line where an `unset` fails or one of them
keeps a name reference or a value. One function, `own_directory`, makes the directory that each name holds:
the lab step's, the QEMU lane's for the copies of its inputs, and the Quint lane's for its tools build.
`mktemp` runs in a shell that ignores TERM and INT, the two signals that stop a lane. The name takes the
output of `mktemp` only where `mktemp` exited 0. `STARTING` holds a stop from ahead of `mktemp` until the name
stands, as `deadline` holds it for its tool; where the QEMU lane holds `STARTING` already, it stays held.

The lane's status is its steps'. The exit trap at the three places ignores TERM and INT ahead of its removal,
and a removal that fails there leaves the lane's status as it was; `rm` says its own line. Until now a removal
that failed there ran the lane's `ERR` trap inside the exit trap and ended the lane with status 1 and a
failure line that named no step, also where every step had passed. This answers the open item "a removal that
fails fails the lane" in the entry of 2026-12-28 in [Decisions](../DECISIONS.md) that opens "The `workspace`
lane's lab step builds into a directory"; that entry keeps its words.

The invariant: the exit trap removes a directory of this run or nothing.

Reason: the trap read a name that the lane did not own. Under a name reference that a startup file left, the
step wrote its directory's name into a local name of its function, and the trap read the caller's variable
behind the function's return, or what the function wrote into that local later: it removed that path or left
the step's directory behind. The name took what a failed `mktemp` printed. A stop to the lane's process group
ended `mktemp` between the making of the directory and its naming, and the directory stayed.

One moment stays: a stop that arrives while the shell enters the exit trap, ahead of the trap's first
command, runs the stop handler inside the trap, whose `exit` ends the shell there, and leaves the directory.
