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

**Amended 2027-01-02.** This entry was written on a branch that main had
not joined, and four of its sentences do not hold in the tree that joins
main. This stands in their place.

- "the driver writes the samples file, and the program its lines and its
  sentence, while the client runs, ahead of the stop": the driver writes
  the samples file while the client runs. The program writes its lines and
  its sentence behind its client's stop, as the entry
  [of the stop signals](2026-12-31-2140-end-to-end-takes-its-stop-signals.md)
  has it, and a line that is not written whole ends the run at status 1
  there as well.
- "or to a pipe whose reader has closed, raised a signal whose default
  action ended the process", and "so `page_command` starts with the
  dispositions the program was started with": the program has an ordinary
  Rust `main`, and the Rust runtime sets `SIGPIPE` ignored ahead of it, so
  a write into a closed pipe ended no process before this entry either.
  The call newly changes `SIGXFSZ` and `SIGTTOU`. A child of
  `page_command` starts with those two as the program was started with,
  and with `SIGPIPE` at its default action, which `std::process::Command`
  gives it.
- "`the_children_start_ahead_of_the_client_and_none_outlives_a_start_that_fails`
  holds the order of the call and its refusal": that case holds that the
  call finds both children and that its refusal starts no client. That the
  call stands once, behind the children and ahead of the client's start,
  `the_program_s_body_takes_a_run_with_page_command_from_its_words_to_its_client_s_stop`
  holds.

The call is made in `started`, as this entry says, and `main` hands it in,
as the entry of the stop signals states: its form of this repair is the
one the tree holds. The case
`a_samples_file_at_the_file_size_limit_stops_the_run_at_status_1_and_ends_no_process`
hands the program's body the library's call, as `main` does. Reason: main
built the same repair beside this branch, with the client's stop ahead of
the run's report, and the two were joined with main's form standing.
