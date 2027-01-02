# 2027-01-02. The lane's exit traps read a name that the line ahead of them has cleared

`scripts/rust-lane.sh` makes a directory at three places and removes it by a trap on the shell's exit: the
lab step's under `LAB_DIR`, the guest lane's copies of its inputs under `QEMU_REFERENCE`, and the Quint
lane's tools build under `QUINT_TOOLS`. One line changes at each place, the line ahead of the trap. Each
trap and each assignment keeps its bytes.

The line read `unset -v NAME`. It now reads
`unset -n NAME && unset -v NAME && [[ ! -R NAME && -z ${NAME+set} ]] || fail "…"`, the form in which the
script's head clears `BASH_ENV`: it clears a name reference and a value that a startup file or the
environment left. A name that does not clear, as a readonly one, ends the lane at that line through `fail`,
with status 1 and one line of the lane's own beside the shell's:
`NAME does not unset and may hold a directory this run did not make`.

What the name holds, and for how long. Behind the line the name is no name reference and has no value, and
the trap of the next line reads that name. From there to the shell's exit, or to the lane's own removal in
the guest lane and in the Quint lane, the name holds what the script assigns to it, as before this entry:
what `mktemp` printed, also where `mktemp` exited with another status than 0 at the lab step and in the
Quint lane; the empty string behind such a `mktemp` in the guest lane; and in the Quint lane, behind the
first value, what `cd` and `pwd -P` print for it. This entry changes none of those assignments, and it says
no more of the name than that the line ahead of the trap leaves it clear.

Reason: the trap read a name that the lane did not own. Under a name reference that a startup file left,
`unset -v` cleared the variable that the reference named and left the reference. The step then wrote its
directory's name into a local name of its function, and the trap read the caller's variable behind the
function's return, or what the function wrote into that local later: it removed that path or left the
step's directory behind.

What a caller sees. A lane whose startup file left a reference or a value under one of the three names runs
as a lane with none; that holds for a reference to a readonly name too, which ended the lane at the error
trap before. A readonly name ends the lane where it ended it before, at the line that clears the name, ahead
of the trap; the failure record holds the line above where it held the error trap's
`rust-lane.sh failed at line N`. A readonly reference ends the lane in the same way. Before, the lane went
on under a readonly reference whose target `unset -v` could clear, and ended at the error trap where that
target was readonly. For the `workspace` lane and the Quint lane the line stands behind the unlink of an
earlier run's records. In the guest lane it stands ahead of that lane's own unlink, as before, and the
summary reads this run's failure record as red beside an earlier report. A removal that fails in the trap
fails the lane, as before: the error trap runs there and ends the lane with status 1 and a failure record,
also where every step passed.

This entry narrows no sentence of [Decisions](../DECISIONS.md) and answers no open item of its entry of
2026-12-28 that opens "The `workspace` lane's lab step builds into a directory": the item "a removal that
fails fails the lane" stands unanswered and unchanged, and an earlier text of this entry that answered it
is withdrawn.

What stays open. The trap removes by a path under a name; it does not remove only a directory that this run
made. Six limits stand, none of which is new with this entry:

- A stop between the making of a directory and its naming leaves that directory behind, as a lane that is
  killed does.
- A startup file that makes another name of the script a name reference to one of the three names lets an
  assignment to that name change what the trap reads: the lane clears the three names and not each name of
  the script.
- The guest lane's and the Quint lane's own removal stands ahead of the line that takes the trap away, so a
  stop between the two lets the trap remove by a path that is free again.
- The trap holds a path and not the directory's identity.
- At the lab step and in the Quint lane the name takes what a `mktemp` that failed printed, and the trap
  removes that path. Where that `mktemp` made the run's directory and printed its path, the trap so removes
  the directory that the run made; where it printed another path, the trap removes that one.
- The Quint lane names its directory a second time, by what `cd` and `pwd -P` print for the first name, and
  the trap and the lane's own removal remove by that second path. Where the first name is empty, as behind
  a `mktemp` that exits 0 and prints nothing, `cd` stays in the lane's working directory and the second path
  is that directory.

The cases, of the test target `tools` of `crates/kestrike-tools`: a reference at each place
(`a_lab_name_left_as_a_reference_leaves_a_directory_the_caller_s_environment_names` and
`a_lab_name_left_as_a_reference_to_a_local_of_the_lane_leaves_no_lab_directory_behind` of `rust_lane_build`,
`a_tools_name_left_as_a_reference_to_a_local_of_the_lane_removes_the_lanes_build_alone` of `rust_lane_quint`,
`a_reference_name_left_as_a_reference_to_a_local_of_the_lane_removes_the_lane_s_copies_alone` of
`rust_lane_asan_qemu::qemu`); a readonly name at each place; a readonly reference at the lab step and in the
Quint lane; the three lines by their bytes, in
`the_lab_step_sets_the_lab_cfg_in_three_commands_and_requires_each_lab_case_and_block` of `rust_lane_text`;
a `mktemp` that makes the run's directory, prints its path and exits 1, at the lab step and in the Quint
lane, after which the lane ends with status 1 and its record and no directory is left; and
`a_removal_that_fails_at_the_lane_s_end_fails_the_lane` of `rust_lane_build`, which holds the item of
2026-12-28. The cases of a reference and of a readonly reference fail over the lines as they read before.
The cases of a readonly name, of a `mktemp` that makes its directory and fails and of a removal that fails
pass over them, since this entry changes none of those results.
