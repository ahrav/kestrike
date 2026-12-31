# 2026-12-31. The reopen of a held file keeps its two limits

`reopened_within` of
`crates/kestrike-tools/src/verify_receipts/register.rs` opens for reading
a file that its caller holds through a descriptor. It keeps two limits. It
needs one descriptor more than its read asks, since its look at the
descriptor's entry stays open through the open for data. And that open
names no `O_LARGEFILE`, so one made for file offsets of 32 bits refuses a
file of 2 GiB or more.

Reasons:

- A caller that needs the file refuses its read at either limit: the entry
  of the suite command's runner then starts no test program. Two callers go
  on without the file. `lane-read killed` writes its line of an unknown
  outcome, and the walk of a crate's roots that is not strict leaves the
  file out (`crates/kestrike-tools/src/control_text/roots.rs`).
- The project builds no 32-bit target.
- The file is one of the inputs that
  `verification/measurement/targets/workload-io2-served.json` lists by
  digest, so a repair puts every counted run of that measure on a new
  input, for a gain that no run has asked for.

What brings the repair back: a run that meets either limit, a 32-bit
target, or the next change of that file for a reason of its own.

The entry of the suite command's runner reads the end of its file through
that reopen and states both limits (`line_ended` of
`crates/kestrike-tools/src/tools/suite_with_selection/runner.rs`). This
replaces no entry. Decided in the owner's place.
