# 2026-12-31. `kestrike-end-to-end` sets the three write signals ignored ahead of its client's start

From 2026-12-31 the program sets `SIGXFSZ`, `SIGPIPE` and `SIGTTOU`
ignored for its process through the library's
`native::ignore_write_signals`, in `started` of
`crates/kestrike/benches/end_to_end/program.rs`: behind the two children
of `page_command` and directly ahead of its call of the hosted client's
start. Where the system refuses the call, the run ends at status 2 with
`the write signals: ` and the system's word, with both children ended
and no client started. Before, the program made that call in one place,
ahead of its sentence of a containment.

What changes for a run: the driver writes the samples file, and the
program its lines and its sentence, while the client runs, ahead of the
stop. A write that starts at or past the process's file size limit, or
to a pipe whose reader has closed, raised a signal whose default action
ended the process with the client unstopped: no release ran and the
port's stop was not proven. Such a write now fails as a write. The
driver stops at the file's fault, or the line is not written whole, the
run ends at status 1 with the sentence the program had for it, and the
client is stopped. A write to the controlling terminal from the
background goes through, where `SIGTTOU` stopped the process with its
client running. The stay behind a containment finds the three signals
ignored and makes no call of its own.

The children are made ahead of the call. A program that the process
starts inherits each of the three dispositions, so `page_command` starts
with the dispositions the program was started with, as before.

Reason: by the library's rule a caller whose writers reach a descriptor
makes the call ahead of its first custody
(`crates/kestrike/src/native/handoff.rs`), and the hosted client's start
is this program's first custody of a device. A measured run and the
exercise of an owner's loss start the program with its samples file on a
disk and its streams on the files or pipes of a launcher.

Limits: a signal of another kind whose action ends the process still
ends it with no stop, as the module's text states. The case
`a_samples_file_at_the_file_size_limit_stops_the_run_at_status_1_and_ends_no_process`
runs the program's body over the cases' double, in a child whose file
size limit stands under the samples file's length, and
`the_children_start_ahead_of_the_client_and_none_outlives_a_start_that_fails`
holds the order of the call and its refusal. No run with a hosted client
on a device was made for this entry.
