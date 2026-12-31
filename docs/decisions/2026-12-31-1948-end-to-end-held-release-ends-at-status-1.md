# 2026-12-31. `kestrike-end-to-end` ends at status 1 or above where its client's stop held its release

From 2026-12-31, where the report of the hosted client's stop holds a
release that a stage held, the program ends at the run's status or at 1,
whichever is higher, behind one more sentence on the error stream:
`the hosted client's stop held its release at the stage ` and the stage
in the library's name for it, as `EnvironmentFinish` or `Undo`
(`behind` and `held_at` of `crates/kestrike/benches/end_to_end/program.rs`).
The sentence names the stage alone and holds no cause. The program does
not stay for such a report: the report holds a release, so the stop
joined the polling thread, and the library leaves the process free to
end behind it. A report that holds no release keeps the process, as
before, and a release that ran to its end leaves the run's status as it
is.

Before, a report that held a release ended at the run's own status,
whole or held. A run whose samples file closed then ended at status 0
behind a release that did not run to its end.

Reason: a release that a stage held left that stage and each stage
behind it undone. The process keeps the memory that release kept, and
behind a held release the library keeps its mark of the boot in the
mappings' directory, so a later start over that directory in the same
boot is refused until the host is rebooted. A launcher that reads
status 0 takes the host as it was before the run.
`kestrike-client` ends at 1 for a held release for the same reason
(`crates/kestrike/src/native/hosted.rs`).

Limits: the sentence is the program's own and not the line that the
library's `StopReport` prints of itself, which the program uses for no
report, as it words its two sentences of a containment itself. The case
`a_contained_start_and_a_stop_that_returns_no_release_keep_the_process`
holds the decision by rows written out, a held release at each of the
run's three statuses among them, and
`a_stop_that_held_its_release_is_said_once_and_ends_at_status_1` the
sentence on the error stream through the program's body over a client
whose stop holds its release. No run with a hosted client on a device
was made for this entry.
