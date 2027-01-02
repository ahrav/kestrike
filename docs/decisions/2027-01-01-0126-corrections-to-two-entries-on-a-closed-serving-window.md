# 2027-01-01. Three passages of two entries on a closed serving window are corrected here

This corrects sentences of two entries of
[the decision record](../DECISIONS.md) and leaves both in place: the entry
of 2026-12-27 that opens "The alarm catalog pages on a serving owner whose
last Report that showed it holding is more than 60 s old", and the entry of
2026-12-29 that opens "The alarm catalog tickets a serving owner whose
report carries a refusal of its read gate". Each bullet quotes the entry's
words and says what holds in their place. A Report here is the tenure's
reservation command, and a report the host's sealed one.

- 2026-12-27: "under the failing form a tenure that has a suffix block to
  write while its window is still open ends by itself, the metadata failed
  past the block's retries and the owner's state naming a rerun, so the
  page reads the tenure that had none". The tenure ends by itself ahead of
  any page only where the block's failed writes pass the volume's retries
  before the serving window closes. A Report that ends failed closes the
  window at once, and the metadata's steps return at the window's check
  ahead of the block's retry (`metadata_staging_admitted` in
  `crates/kestrike/src/storage/volume/authority.rs`, ahead of `stage_delta`
  in `crates/kestrike/src/storage/volume/checkpoint.rs`). The failed write
  is counted when it is applied, and its charge to the block's retries
  waits: no further write of the block is sent, and the tenure keeps its
  state and names no rerun. So the page reads a tenure that had no block,
  and one whose window a failed Report closed while a failed write of its
  block waited. Once a Report opens the window again, the waiting failure
  is charged to the retries as they stand: where it was the last that they
  hold, the metadata ends failed and the owner's state names a rerun, so
  that tenure ends behind the window's opening; otherwise the block is
  sent again, and by no rule at once: it goes once the volume has room for
  the write, its recovery I/O share has budget and the window admits it
  (`stage_delta`, and `submit` in
  `crates/kestrike/src/storage/volume/metadata.rs`).
- 2026-12-27: "the page can also fire behind a stop of the owner's process
  that outlasted the number over a device that answers, on a report sealed
  from the first status behind the stop". That holds, and it is one way
  among others. The page fires the same way for an owner that lives and
  can send no Report for longer than the number. A submission that the
  owner's full command table or the device's full queue turns away is one
  example: it records no new cause and leaves the Report due
  (`authority_reports` in
  `crates/kestrike/src/storage/volume/authority.rs`). While the window is
  open a report of that time reads no refusal; behind the window's end it
  reads the cause that the tenure recorded earlier, or `admission` where
  it recorded none. Sending a Report renews nothing: the window renews,
  from that Report's submission, on an answer that comes inside the
  Report's deadline and shows the owner's own pair holding, where the
  Report was submitted behind the last close that the owner recorded
  (`renew_after_close` in `crates/kestrike/src/failover/serving.rs`). An
  answer in time with an error status closes the window at once or leaves
  it closed, a Report with no answer closes nothing and leaves the window
  to run to its end, evidence of another holder withdraws the tenure, and
  a late answer renews nothing and need not close the window. A window
  that renews from the shard record opens on no Report and renews on the
  owner's reads of that record (`authority_renewal` in
  `crates/kestrike/src/storage/volume/authority.rs`). The firing report
  does not tell a stop from such a time, so `admission` beside an aged
  Report proves neither. A submission that is turned away for another
  reason than a full table, a full queue or a lost device is another
  matter: it sends no command, records `report-malformed` and tries again
  a Report period later.
- 2026-12-29: "and a process that stood still or a shard record that did
  not answer, for which the gate names `admission`". The gate names
  `admission` for each refusal of a tenure that has recorded no cause. A
  Report that a live owner could not send leaves that reading where the
  gate refuses and the tenure has recorded no cause: a submission turned
  away as busy records none, and one turned away for another reason
  records `report-malformed`, as the bullet above states. An age of null
  beside the label shows neither what the window renews from nor how long
  anything was silent: the age reads null where the window renews from
  the shard record, where no window has started and where the status was
  built with no reading of the serving clock. The guide sends its reader
  to the store's guide only where that owner's window is known to renew
  from the shard record and the store's own counts in the entry rose.

`docs/runbooks/failover/RB-route-device.md` states the three at its
revision 91: in its rows of `owner-report-stale`, `serving-window-closed`
and `write-failed`, in its section on the page and in step R2. Step R2 of
that revision reads two reports that both carry `admission` and an age
that rises by the time between them as no renewal in the two samples:
they show neither that the process lives now nor that no Report ended
between the two seals. It reads a tenure's end from `entries.tenure`,
`entries.serving` and `entries.withdrawal`, each by itself, and from
`entries.exit` alone it reads none. A status of `received`, `draining` or
a `resumed-` label shows that the request ended no tenure. The statuses
`withdrawn`, `waiting`, `exited` and `overtaken` are set where a tenure's
serving closed or withdrew (`observe_with` in
`crates/kestrike/src/failover/report.rs`), and `restarting-planned`,
`restarting-transfer-refused` and `restarting-transfer-unknown` behind a
tenure's withdrawal; the three fields then show that end. No production
code sets `restarting-deadline`, `restarting-refused-target` or
`restarting-refused-volume`: on one of them, and on a status outside
these lists, the guide escalates to `{escalation_owner}`.

Reason: the three passages were read again on 1 January 2027 against the
volume's code, and each said more than the code holds. Four histories of
`crates/kestrike/src/net/takeover_history_tests/alarm_histories/device.rs`
show the cases the entries left out: a block whose write fails on the turn
in which a failed Report closes the window, once as the first write of
the block and once as the last that its retries hold; a device whose queue
turns each submission of a Report away for longer than the number; and a
tenure that resumed an exit request ahead of a stall.

2027-01-02. Four sentences above were read again against the code. Each
stays as it stands, and this part says what it does not keep or what
stands beside it. `docs/runbooks/failover/RB-route-device.md` states each
behind the sentence it belongs to.

- "The tenure ends by itself ahead of any page only where the block's
  failed writes pass the volume's retries before the serving window
  closes." NOT KEPT for a short closing, read from the code: where a
  failed Report closes the window while the failed write that passes the
  retries waits, and the window opens again before the Report's age
  passes the page's number, the waiting failure is charged at that
  opening and the tenure ends with a rerun ahead of any page
  (`stage_delta` in
  `crates/kestrike/src/storage/volume/checkpoint.rs`, behind the window's
  check of `metadata_staging_admitted` in
  `crates/kestrike/src/storage/volume/authority.rs`). No case runs a short
  closing with such a write waiting: the history of the last retry in
  `crates/kestrike/src/net/takeover_history_tests/alarm_histories/device.rs`
  shows that charge behind a closing longer than the number, and no more.
- "So the page reads a tenure that had no block, and one whose window a
  failed Report closed while a failed write of its block waited." Read
  from the code, it reads a third tenure as well: one whose block held a
  record and had no write yet when a failed Report closed the window,
  since the metadata's steps return at the window's check ahead of the
  block's write. No case runs that tenure under a failing Report.
- "the window renews, from that Report's submission, on an answer that
  comes inside the Report's deadline and shows the owner's own pair
  holding, where the Report was submitted behind the last close that the
  owner recorded". NOT KEPT for one input, a registrant beside the owner's
  own pair that the owner refuses, as a second record of its own host ID
  is: such an answer in time renews nothing and withdraws the tenure
  (`authority_terminal` in
  `crates/kestrike/src/storage/volume/authority.rs`; the case
  `a_lapsed_deferral_keeps_the_immediate_flip_of_a_foreign_holder_and_a_duplicate_own_record`
  of `crates/kestrike/src/storage/volume/authority_tests.rs`).
- "a submission turned away as busy records none, and one turned away for
  another reason records `report-malformed`". A submission that is turned
  away because the device is lost stands beside the two: it records no
  cause and loses the volume (`authority_reports` in
  `crates/kestrike/src/storage/volume/authority.rs`).

Reason: each of the four holds for the inputs its entry had in view, and
for one input more it says more than the code does or leaves a case out.
A sentence of this record stays as it was written, so what it does not
keep stands behind it under its own day.
