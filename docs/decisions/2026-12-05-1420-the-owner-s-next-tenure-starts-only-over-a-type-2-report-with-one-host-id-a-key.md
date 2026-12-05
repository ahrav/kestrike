The five places that send a registrant cause to the requester's own next
tenure name two more conditions: the Report shows a type-2 reservation,
and no key stands under two host IDs. The places are step 2, step 4's
first case and step 5's Precondition of
`docs/runbooks/failover/RB-retirement.md`, and the section on a full
registrant table and step F2's Deviation of
`docs/runbooks/failover/RB-hold-device.md`. Each says where a Report that
fails either goes: the restart refuses it at its Report #1, ahead of its
bump, and the request stands at step 3's escalation. Step 5 cites
`ReportError` in `crates/kestrike/src/storage/device/reservation.rs`
by path, so RB-retirement's index entry anchors that declaration and
`runbooks_sha256` of `verification/readiness/failover.json` is the
index's digest again. Reason: the restart's parse refuses both Reports,
and the volume record's own tests admit a table with one key under two
host IDs where the record lists one of the pairs and classes the other
`Registration::Ended`. The conditions as they stood sent that table to
an irreversible restart, which asked for the retirement again and sent
the operator back to reads that held as before. The sentence on refused
Reports names types 1 and 3 to 6 alone, the types whose refusal asks for
the retirement again. Under type 0 nobody holds, so the condition on the
holder excludes it and step 5's Deviation routes its `unheld` refusal; a
type byte NVMe reserves reads as an unreadable Report, which holds with
no flip (`ReportError::refusal`). The rows
`Report #1 two host IDs under an ended key` and `Report #1 rtype 1` to
`Report #1 rtype 6` of
`crates/kestrike/src/failover/restart_tests.rs` run the two refusals.
Each row of `REGISTRANT_EDITS` there names the volume record it runs
over: over the record that lists the own pair alone, the two rows under
one key are unrecorded registrants, which the verdict refuses whatever
the parse does, so that row would not show the parse's refusal.
