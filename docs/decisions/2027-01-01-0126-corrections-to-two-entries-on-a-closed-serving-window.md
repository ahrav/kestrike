# 2027-01-01. Three passages of two entries on a closed serving window are corrected here

This corrects sentences of two entries of
[the decision record](../DECISIONS.md) and leaves both in place: the entry
of 2026-12-27 that opens "The alarm catalog pages on a serving owner whose
last Report that showed it holding is more than 60 s old", and the entry of
2026-12-29 that opens "The alarm catalog tickets a serving owner whose
report carries a refusal of its read gate". Each bullet quotes the entry's
words and says what holds in their place.

- 2026-12-27: "under the failing form a tenure that has a suffix block to
  write while its window is still open ends by itself, the metadata failed
  past the block's retries and the owner's state naming a rerun, so the
  page reads the tenure that had none". The tenure ends by itself only
  where the block's failed writes pass the volume's retries before the
  serving window closes. A Report that ends failed closes the window at
  once, and the metadata's steps return at the window's check ahead of the
  block's retry (`metadata_staging_admitted` in
  `crates/kestrike/src/storage/volume/authority.rs`, ahead of `stage_delta`
  in `crates/kestrike/src/storage/volume/checkpoint.rs`). The block's
  failed result then waits, no further write of the block is sent, and the
  tenure keeps its state and names no rerun. So the page reads a tenure
  that had no block, and one whose window a failed Report closed ahead of
  the block's last retry. Once a Report shows the owner holding again, the
  block's write is sent again.
- 2026-12-27: "the page can also fire behind a stop of the owner's process
  that outlasted the number over a device that answers, on a report sealed
  from the first status behind the stop". That holds, and it is one way of
  two. The page fires the same way for an owner that lives and can submit
  no Report for longer than the number: a submission that a full queue of
  the device or a full command table of the owner turns away records no
  cause (`authority_reports` in the same file), the window runs out, and
  each report of that time reads `entries.refusal` `admission` until the
  device takes a Report. The firing report does not tell the two apart, so
  `admission` beside an aged Report proves neither.
- 2026-12-29: "and a process that stood still or a shard record that did
  not answer, for which the gate names `admission`". The gate names
  `admission` for each refusal of a tenure that has recorded no cause. A
  Report that a live owner could not submit leaves that reading as well.

`docs/runbooks/failover/RB-route-device.md` states the three at its
revision 89: in its rows of `owner-report-stale`, `serving-window-closed`
and `write-failed`, in its section on the page and in step R2. Step R2 of
that revision also reads a tenure's end from `entries.exit` by the status
alone: `withdrawn`, `waiting`, `exited`, `overtaken` and a `restarting-`
label stand beside a withdrawn tenure, and `received`, `draining` and a
`resumed-` label stand on a tenure that runs on.

Reason: the three passages were read again on 1 January 2027 against the
volume's code, and each said more than the code holds. Three histories of
`crates/kestrike/src/net/takeover_history_tests/alarm_histories/device.rs`
show the cases the entries left out: a block whose write fails on the turn
in which a failed Report closes the window, a device whose queue turns each
submission of a Report away for longer than the number, and a tenure that
resumed an exit request ahead of a stall.
