# 2027-01-02. The line `fills-open` names the end of the hold on uploads alone, also where the load left objects out

This adds to the entry of 2026-12-29 in `docs/DECISIONS.md` that opens "An owner
whose fills stand held at its first serving turn writes `fills-open`". That entry
asks for a reading of the end of the hold and does not name an object that a load
left out.

`Volume::holds_fills` in `crates/kestrike/src/storage/volume/readiness.rs`, which
`serve` alone reads, asks for the hold on uploads and for nothing else. Two states
set that hold, and both end as they did: `until-log-opens` with the open of the
log, and `until-first-publish-failed-unit` with the first Publish.

Reason: behind a warm start that left an object out, as one that had expired, the
function also read true for the units that the load kept aside. The open of the
log ended the hold and uploads were taken, and the line came only with the first
Publish. In between the device runbook told the operator that the log was closed,
and after a minute to escalate.

A tenure that starts to serve with its log open and left-out units alone has no
hold on uploads, so it writes no line. The recovery line names those units, as
`until-first-publish-left-out`, where the first hit comes ahead of the first
Publish and behind the end of the hold.

Not taken: a second line at the first Publish. No upload waits for that turn.
