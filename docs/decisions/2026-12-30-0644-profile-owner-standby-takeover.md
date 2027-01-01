# 2026-12-30. The manifest holds the profile `owner-standby-takeover`, pending on every row

The hardware manifest holds the profile `owner-standby-takeover`, `pending` on
every platform row, and the readiness record is pinned to the manifest that
holds it. The profile has two roles, `owner` and `standby`, one on each owner
host of a lab pair, each with one ignored case of
`net::host_pair_tests::exercise`; the role `standby` starts once the role
`owner` printed that its processes were killed and its unit is held stopped. It
holds the evidence gate of `pk1-process-kill` and no role with a `kill`: the
signal is sent inside the owner's case, outside the lane's kill custody. The
standby's case lists the premise line, the limit line and the line on what
starts the takeover of `nominate` among its witnesses, so a record of the lane
holds them or draws no credit.

Reason: the owner's case ends the supervisor's unit by a SIGKILL that the case
sends through the service manager, outside the lane's kill custody, and the
standby's case runs a takeover whose fence a lab command wrote over listings
stated from the configuration. The profile moves to `runs` by a ruling on the
platform rows.

The lane starts no case of a profile on a row where it is `pending`, so nothing
credits the profile, and neither case has run on a host. The four recorded
documents of the tools crate that hold the manifest's bytes are derived from
those bytes by the closed list of substitutions that the manifest's earlier
changes used, since their recorders are deleted.

Who ruled: changing the hardware manifest is the owner's. The lead of the work
on the exercise ruled in the owner's place, on 30 December 2026, that the
manifest takes the profile `owner-standby-takeover`, `pending` on every
platform, and that the readiness record takes its pin of the manifest's final
bytes; and, on 1 January 2027, that the profile does not leave `pending` while
a finding at high of the whole read of the change that brought the takeover's
exercise stands open, or while the hardware lane finds a role's readiness by a
search of a case's whole output.

This replaces no decision.
