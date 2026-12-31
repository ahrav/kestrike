# 2026-12-31. Step D2 of RB-hold-device makes no bind and starts no bind unit on a recurring `driver` or `ready`, makes no release behind an install that refused for the recorded size, and opens a provider case behind another check only where the EC2 reads show the impairment

This file holds what was decided for the Deviation of step D2 of
`docs/runbooks/failover/RB-hold-device.md`, with the reason of each part
and what it replaces. The runbook holds the operator's words.

**No bind on either label.** Where `driver` or `ready` recurs beside a
shard record of shared reach, the step makes no bind and starts no unit
`kestrike-bind.service`, on a host that booted since the owner last
served as on every other. Both labels go by the step's one read,
`kestrike-inspect bind-record`, and by the ends of that read. The passage
keeps the fact that a reboot returns the volume's controller to the
kernel's driver until a bind of the new boot, and it says that neither
label shows whether that bind was made. The step's Effect stays
READ-ONLY.

Reason: the label `driver` stands for three conditions of
`restart::Driver`, a held device address or lock, a kernel binding and a
stale record (`driver_check` in
`crates/kestrike/src/failover/report/recovery.rs`), and a bind ends no
held address or lock. The step is READ-ONLY, the same Deviation says
that the runbook runs no bind and no release, and RB-bind-volume puts a
planned bind behind a reboot on `{escalation_owner}`'s word and takes a
routed hold with no bind and no start of the unit. An order to bind
inside the step stood against all three.

This part replaces two sentences of revision 132 of the runbook: the
order "Make that bind first", with its rule to suspect the device only
where `driver` recurs behind the bind, and the sentence that sent
`ready` alone to the read. It replaces no entry of
[Decisions](../DECISIONS.md).

**No release behind an install that refused for the recorded size.**
`SpdkAttachError::Geometry` has two ends in this build. A restart's
attach that refuses with it reports `geometry-mismatch`, and that hold
keeps its route: beside a shard record of shared reach, a release and a
new bind by the item of RB-bind-volume step 3. An install on a withheld
attach that refuses with it reports `ready` with
`SpdkAttachError::Geometry` in the owner's line and hands the driver
back with its controller attached. That hold takes no release and goes
to `{escalation_owner}` with the entry, the read and the line.

Reason: the fencer turns an attach error of its connect into a driver
condition, and it keeps an install's attach error as the cause behind
the ready step (`Fencer::connect` in `crates/kestrike/src/host/fencer.rs`
and the cause that `crates/kestrike/src/host/recover.rs` forms). The
case `an_install_s_attach_error_is_the_cause_of_the_restart_that_refuses_behind_it`
of `crates/kestrike/src/host/cause_tests.rs` holds the second end. The
release of RB-bind-volume's item serves a refused attach. Behind the
install the attach was made, and the owner's own stop and detach alone
give the controller up.

This part replaces the clause of revision 133 that read every line
which names `SpdkAttachError::Geometry` as one that this build reports
as `geometry-mismatch`. It replaces no entry of
[Decisions](../DECISIONS.md).

**A provider case behind another check only where the EC2 reads show
the impairment.** Where another check recurs on every rerun, or a hold
with no check recurs with no check, and no standby takes over, the step
reads the volume's EC2 status as step V1 does and opens the provider
case of step V3 only where those reads show the impairment. Where they
show none, or one of them gave no answer, it opens no provider case and
escalates the recurring hold to `{escalation_owner}` with the entry and
the EC2 replies or the error of the read that failed.

Reason: step V3's Precondition admits a provider case only behind reads
that show the impairment, and the same Deviation already holds a
refusal that names a cause of the device to that rule. A check that
recurs is evidence of the host and shows nothing of the volume, and the
old sentence opened a case on it alone.

This part replaces the sentence of revision 135 that sent every such
hold to a provider case behind the read, whatever the read showed. It
replaces no entry of [Decisions](../DECISIONS.md).

Limits: no run on a host has rehearsed the step. The read shows a state
that can cause the refusal and replays no attach, as the runbook states.
