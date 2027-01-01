# 2027-01-01. A status publish of the reconciler that finds no room ends no run

A tick of `kestrike-reconciler run` whose status files find no room goes
on to the next tick where the store client reads admitted (`roomless` in
`crates/kestrike-reconciler/src/status.rs`, the match behind the publish
in `run.rs` beside it). No room is a full file system, a used-up quota or
the process's file size limit. The tick prints
`the tick's status did not publish: <error>` on standard error and no
status line, and the first tick that finds room publishes its own status.
Every other failure of a publish ends the run at exit 4, as before, and
so does a start that cannot write its `watermark`.

Reason: the unit starts no run again behind exit 4, which stands for a
state directory to repair. Here another program filled the disk for a
time and nothing wants repair. The run ended on that one tick, and every
alarm row that reads the zone's status had no reading until a person
started the unit: 13 of those rows are pages, and each reads a missing
status as quiet. A disk that stays full is still seen where the evaluator
has accepted a status of that zone: while no new seal is placed it accepts
none, so `status-late` and `status-absent` fire as for a stopped service.
Ahead of the first accepted status neither row has a series to read absent
and neither fires, as before. And a loss that begins and ends inside a few
ticks without room pages nobody, since no status states it.

The entry of 2026-12-27 in `docs/DECISIONS.md` on `LimitNOFILE=` stands: a
publish that finds no file descriptor ends the run at exit 4. That cause
is another one. The run itself holds the descriptors, a limit that a site
set too low is met again until the site changes it, and the site keeps the
limit at 128 or above so that no run meets it. The room is the file
system's, other programs take it and give it back, and no setting of the
unit keeps it free.

A publish that finds no room leaves one of three pairs, by the step of
`replace` in `status.rs` that failed: both files as they were; the tick's
new seal, or no seal where it had none, beside the older document; or both
new files in a directory whose last sync failed.

A failed publish removes the files it staged. At most one staged file of
each name stood before, since each publish removes the last one ahead of
its own, so they did not add up. But one could hold the last free bytes
through the next tick's reads, where a raise that replaces the `watermark`
whole needs room, and a raise that finds none ends the run at exit 3.

What this costs:

- The document in the state directory can be as old as the time without
  room, where it was at most one tick old. A run that ends in that time
  leaves its next run the refusal by succession of that document. Where
  the ended run had admitted a file since and then the refused one behind
  it, the next run refuses that file until its bytes change; and a file
  that the run refused in that time alone is the next run's first
  directory.
- `check` and `install` under `--prior` take the document's word on the
  directory that the loop holds, where its tick started at most three tick
  periods before by the wall clock (`PERIODS` in `base.rs`). Without room
  the loop can have admitted one file or more since, and the candidate is
  then compared with a directory that the loop no longer holds. That takes
  two further edits of the directory file inside those three periods, one
  that the loop admits and one that puts the refused bytes back. The one
  tick whose publish failed ahead of the exit left the same gap before.
- A failed publish removes both staged names, also a file that an earlier
  process left at one of them: the names are the program's own.
- One line a tick on standard error, in the place of the status line.

Not taken: a bound on the ticks without room, behind which the run would
end. An exit would publish nothing either and would need a person.
