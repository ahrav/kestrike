The five places that send a registrant cause to the requester's own next
tenure name a third condition: no row of the Report carries an all-zero
host ID or a key whose epoch or incarnation is 0 or `0xFFFF_FFFF`. The
places are those of the entry
`docs/decisions/2026-12-05-1420-the-owner-s-next-tenure-starts-only-over-a-type-2-report-with-one-host-id-a-key.md`,
which this entry adds to and does not correct: step 2, step 4's first
case and step 5's Precondition of
`docs/runbooks/failover/RB-retirement.md`, and the section on a full
registrant table and step F2's Deviation of
`docs/runbooks/failover/RB-hold-device.md`. Step 5's sentence on refused
Reports names `ReportError::Identity` beside the two errors it named and
says which bits of a key hold each field. It cites `Key::decode` in
`crates/kestrike/src/failover/identity.rs` by path, so RB-retirement's
index entry anchors that declaration and `runbooks_sha256` of
`verification/readiness/failover.json` is the index's digest again.
Reason: the restart's parse refuses a row outside the identity codec at
its Report #1, ahead of its bump, and the restart asks for the retirement
again, since `ReportError::refusal` reads that refusal as
`NotSole::ForeignRegistrant`. Test 4 of RB-hold-device step F1 classes a
registrant by its key and never reads its host ID, so a row with an
all-zero host ID that stands alone under an ended attach's key read
`Registration::Ended` and passed the conditions as they stood: they sent
that table to an irreversible restart, which asked for the retirement
again. A key with a field at 0 or `0xFFFF_FFFF` is the key of no entry
number (`attachment_key`), so test 4 already classed such a row unknown;
the condition names it so that the text states each identity value the
parse refuses with the flip. The rows of `OUTSIDE_THE_CODEC` in
`crates/kestrike/src/failover/restart_tests.rs` run the five values at
the restart. No typed host ID or key holds one of them, so each row edits
the bytes of an encoded Report, and
`each_row_outside_the_codec_refuses_the_parse_with_its_identity_error`
ties each row to its error.
