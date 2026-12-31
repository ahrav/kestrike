# 2026-12-31. A lane case over a mount reads an exit of 1 by the run's own mark

`Lane::mount_kept` of `crates/kestrike-tools/tests/rust_lane/mod.rs`
judges the run that `Lane::over_mount` started by that run's own marks
and starts no process.

The wrapper of `over_mount` binds a directory, ends at 77 where that
`mount` fails, and then writes the line `mounted` to a file that
`over_mount` made for the run and that only a descriptor reaches. The
wrapper inherits one descriptor, closes it ahead of its `exec` of the
lane's command, and ends at 97 where it cannot write the line. The
`Lane` keeps another descriptor and reads the mark through it. So the
lane's command starts only behind the mark, and no process of the lane
inherits a descriptor of the file.

The rule for an exit of 1:

- With the mark, the 1 is the lane's own exit. The run is judged whole:
  its exit, its failure file and the entry beyond the mount. Every other
  exit behind the mark fails the case, a 77 included.
- Without the mark, the 1 is `unshare`'s, which ended ahead of the
  wrapper's shell. The case says `not run` with the run in its reason,
  reads no file of the lane, and fails under `KESTRIKE_REQUIRE_BODY`.

A run without the mark that ended at 77 met a refused mount and keeps
its `not run` line. A run without the mark that ended at any other
status fails the case with the run in its message.

A probe that stands ahead of its run, `Lane::unshared`, follows the
same rule. It runs the builtin `:` of `bash` under `unshare`, with
`LC_ALL` as `C`. An exit of 0 runs the body. An exit of 1 is
`unshare`'s own failure, and the caller says the case as one that did
not run. Any other end fails the case. `namespaced` says an exit of 1
as a refused propagation mount where `unshare` names
`cannot change root filesystem propagation`, and as a host that makes
no user and mount namespace otherwise.

Reason: `unshare` ends at 1 where it makes no namespace, and a lane
that meets a mount below a tree it removes ends at 1 as well, so the
exit does not say which of the two ended the run. Only the run can say
it. An end that neither host explains is a fault of the fixture; a
`not run` line for it would pass the case in the ordinary gate, which
sets no `KESTRIKE_REQUIRE_BODY`.

This replaces the helper's earlier reading. `mount_kept` started a
second `unshare` that ran `true` behind the finished run, read the run
only where that probe exited 0, and read every 77 as a refused mount.

Rejected:

- The second probe. It answers for a later moment than the run. On a
  host whose user namespaces come and go, a probe that fails behind a
  run that entered its namespace passes a lane that removed the kept
  entry with nothing judged, and a probe that succeeds behind a run
  whose `unshare` ended at 1 fails the case on a failure file that no
  lane wrote.
- A mark at a name in the lane's scratch directory. These cases look
  for a lane that removes a tree it should keep, and a removal that
  reached the mark would turn that run into one without a mark.
- The program `true` in the probe. A host on which `unshare` makes the
  namespace and cannot start `true` read as a host with no namespace.
