# 2027-01-02. The lane's exit traps read a name that the script alone has set

`scripts/rust-lane.sh` makes a directory at three places and removes it by a trap on the shell's exit: the
lab step's under `LAB_DIR`, the guest lane's copies of its inputs under `QEMU_REFERENCE`, and the Quint
lane's tools build under `QUINT_TOOLS`. Two lines change at those places, and nothing else of the three traps.

The line ahead of each trap read `unset -v NAME`. It now reads
`unset -n NAME && unset -v NAME && [[ ! -R NAME && -z ${NAME+set} ]] || fail "…"`, the form in which the
script's head clears `BASH_ENV`: it clears a name reference and a value that a startup file or the
environment left. A name that does not clear, as a readonly one, ends the lane at that line through `fail`,
with status 1 and one line of the lane's own beside the shell's:
`NAME does not unset and may hold a directory this run did not make`.

The lab step's and the Quint lane's assignment read `NAME=$(mktemp -d …) || fail "…"`. It now reads
`NAME=$(mktemp -d …) || { NAME=; fail "…"; }`, which is the guest lane's own form, `… || QEMU_REFERENCE=`:
the line's next command empties the name where `mktemp` failed.

The invariant: the exit trap at the three places removes by a name that this script alone has set, to what a
`mktemp` that exited 0 printed, or it removes nothing.

Reason: the trap read a name that the lane did not own. Under a name reference that a startup file left,
`unset -v` cleared the variable that the reference named and left the reference. The step then wrote its
directory's name into a local name of its function, and the trap read the caller's variable behind the
function's return, or what the function wrote into that local later: it removed that path or left the
step's directory behind. At the lab step and in the Quint lane the name took what a failed `mktemp` printed,
and the trap removed that path.

What a caller sees. A lane whose startup file left a reference or a value under one of the three names runs
as a lane with none. A readonly name ends the lane where it ended it before, at the line that clears the
name, ahead of the trap; the failure record holds the line above where it held the error trap's
`rust-lane.sh failed at line N`. A readonly reference ends the lane in the same way, where the lane went on
under it before. For the `workspace` lane and the Quint lane that line stands behind the
unlink of an earlier run's records. In the guest lane it stands ahead of that lane's own unlink, as before,
and the summary reads this run's failure record as red beside an earlier report. A removal that fails in
the trap fails the lane, as before: the error trap runs there and ends the lane with status 1 and a failure
record, also where every step passed.

This entry answers no open item of the entry of 2026-12-28 in [Decisions](../DECISIONS.md) that opens "The
`workspace` lane's lab step builds into a directory": its item "a removal that fails fails the lane" stands
unanswered and unchanged, and an earlier text of this entry that answered it is withdrawn.

The eight rows of `verification/checkpoint-recovery/ledger.json` are open in this change because
`scripts/rust-lane.sh`, a frozen path of `verification/checkpoint-recovery/project.yaml`, changes here, and
[the file of that ledger's keeper](2027-01-02-0909-checkpoint-recovery-open-again.md), which this change
takes byte for byte, names the file of his own change.

Limits, none of which is new with this entry:

- A stop between the making of a directory and its naming leaves that directory behind, as a lane that is
  killed does.
- At the lab step and in the Quint lane, a stop that arrives inside the assignment of a `mktemp` that prints
  a path and fails runs the stop handler ahead of the command that empties the name, and the trap reads that
  path. The guest lane holds its stop at that line.
- A startup file that makes another name of the script a name reference to one of the three names lets an
  assignment to that name change what the trap reads: the lane clears the three names and not each name of
  the script.
- The guest lane's and the Quint lane's own removal stands ahead of the line that takes the trap away, so a
  stop between the two lets the trap remove by a name that is free again.
- The trap holds a path and not the directory's identity.

The cases, of the test target `tools` of `crates/kestrike-tools`: a reference at each place
(`a_lab_name_left_as_a_reference_leaves_a_directory_the_caller_s_environment_names` and
`a_lab_name_left_as_a_reference_to_a_local_of_the_lane_leaves_no_lab_directory_behind` of `rust_lane_build`,
`a_tools_name_left_as_a_reference_to_a_local_of_the_lane_removes_the_lanes_build_alone` of `rust_lane_quint`,
`a_reference_name_left_as_a_reference_to_a_local_of_the_lane_removes_the_lane_s_copies_alone` of
`rust_lane_asan_qemu::qemu`); a `mktemp` that prints a path and fails at the lab step and in the Quint lane;
a readonly name at each place, and a readonly reference at the lab step; and
`a_removal_that_fails_at_the_lane_s_end_fails_the_lane` of `rust_lane_build`, which holds the item of
2026-12-28. The cases of a reference, of a readonly reference and of a `mktemp` that prints and fails fail
over the lines as they read before; the cases of a readonly name and of a removal that fails pass over
them, since this entry changes neither result.
