# 2027-01-01. Four passages of the decision on too many fetch boxes at load are corrected here

This corrects sentences of the decision of 2026-12-31,
[A hosted start refuses too many fetch boxes at configuration load](2026-12-31-1022-fetch-boxes-above-the-pool-at-load.md),
and leaves that file in place. The decision stands: the load refuses
clients whose `fetch.boxes` together stand above the receive pool's count
less `dataplane.reserve`. Each bullet quotes the file's words and says what
holds in their place.

- "with no stage run and the start unspent, so the corrected value starts
  in the same process". The refused call asks for no reservation: `reserved`
  of `crates/kestrike/src/native/hosted/runtime.rs` returns the
  configuration's refusal ahead of its one call of the reservation. So the
  caller may try the corrected value in the same process. That is no promise
  that the next start comes up. It reads `StartError::Started` where another
  call took the process's one start, and it reads whatever a later check or
  a stage refuses it with.
- "The check stands behind each client's own checks". It stands behind each
  client's checks from its principal through the session policy's two
  values, which `check_client` of
  `crates/kestrike/src/native/hosted/config.rs` runs for each client in
  index order. One check of a client stands behind the boxes: the entries
  against each client's request slots, whose refusal is bare for the first
  client and stands under its index for a later one. The file's own
  paragraph on a second fault names the entries among the checks behind
  the boxes.
- "The client program `kestrike-client` ends such a start ahead of every
  stage: its end record's `failed` reads `unstarted`". What holds is
  narrower: an end record that is published for a start turned away for
  its boxes reads `unstarted`. The program reaches its start only behind
  its own admission: it reads the mappings under their lock ahead of its
  guard, its first count and every stage (`admitted_on` of
  `crates/kestrike/src/native/hosted.rs`). Where that read refuses, as on a
  host whose mappings' file does not stand, the program tries to report
  the refusal on its error stream and ends at status 1 with no new end
  record, whatever the boxes read, before the change and behind it.
  Behind a passed admission the share of the lock, the install of the
  stop signals and the record's publication can each still fail.
- "`KESTRIKE_START_CONFIG_MAPPINGS` (109) on a host with no bound device",
  and in the reason "On a host with no bound device a record with this one
  fault read 109". The record read 109 there under three conditions that
  the sentences leave out. The call got the process's reservation; where an
  earlier call had taken it, the start read `KESTRIKE_START_STARTED` (3).
  The library reserved its own places for the record's entries, which the C
  start prepares behind the reservation; where the process could not, the
  start read `KESTRIKE_START_CONFIG_ENTRIES` (122). And the polling thread
  and its signal mask were set up, and `placed` of
  `crates/kestrike/src/native/hosted/runtime.rs` turned nothing away; where
  the thread, its mask or `placed` refused, the start read
  `KESTRIKE_START_STAGE_THREAD` (200), ahead of the mappings' read. The 123
  for an `engine_bytes` of zero had no such condition: the load gives it
  ahead of the reservation.

Reason: each of the four was read again on 1 January 2027 against the
functions named above and said more than they show.
