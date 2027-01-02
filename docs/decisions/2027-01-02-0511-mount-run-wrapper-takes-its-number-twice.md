# 2027-01-02. The wrapper of a lane case over a mount takes the number of its mark's descriptor twice

`Lane::over_mount` of `crates/kestrike-tools/tests/rust_lane/mod.rs`
gives its wrapper the number of the wrapper's descriptor of the mark's
file twice: in `MOUNT_MARK` and as the wrapper's first word. The wrapper
ends at 97 ahead of its bind, with nothing written, where `MOUNT_MARK`
is empty, holds a character that is no digit, or is not that word.
Behind that check it binds, writes the mark, closes the descriptor and
starts the lane's command as before, with the same exits.

This replaces one sentence of
[the decision of 2026-12-31](2026-12-31-2329-mount-run-marks.md), the
one that opens its second paragraph: "The wrapper of `over_mount` ends
at 97 where `MOUNT_MARK`, the number of its descriptor of the mark's
file, is empty or holds a character that is no digit." The rest of that
decision stands.

Reason: the earlier wrapper held that `MOUNT_MARK` is a number, not that
it is the number the helper gave. Handed the number of another open
descriptor, it wrote the mark there, closed that descriptor and started
the lane; a lane that then ended at 1 left the mark's file empty and was
said as not run. On a sound host the two numbers agree, since `unshare`
hands on its environment and its words as it got them.

A run that left no mark and ended at neither 1 nor 77 fails with those
words. The mark shows the bind and the wrapper's write; a run without
it shows neither, and the message no longer says where that run ended.

The probe that stands ahead of a run has one home as well: `probed` of
`crates/kestrike-tools/tests/process_support/mod.rs`, which the test
target and the library's cases both build. `Lane::unshared` is that
function in the lane's environment, and the probes of `process_support`
and of `reach_measure_hold.rs` call it, where each ran `true` and read
every failed end as a host without the namespace. A Linux host with no
program `unshare` now fails those cases, as it fails every lane case.

`probed` says an end of 1 as not run by `unshare`'s own line alone:
nothing on standard output, and a standard error that opens with
`unshare: `, under the C locale that the probe sets. Every other end of
1 fails the case with the run in its message. The probe's shell starts
with `-p` and so reads no start file, no function and no shell option
of the caller of the case. `probed` takes its bound from its caller:
the bound of a lane's run in `Lane::unshared`, and `PREMISE` in
`reach_measure_hold.rs`. A host with no `bash`, or whose probe runs
past that bound, fails those cases.

Reason: a shell reads the start files of its caller, and one that ends
at 1 ended the probe at 1 ahead of the builtin. That read as a host
without the namespace, on a host that makes it, where the `true` of the
earlier probes read no such file and ran the body. An exit of 1 alone
does not say that `unshare` made it; its line does. An `unshare` that
does not know one of its words writes such a line at 1 as well: that
stays a limit, since each caller's words stand in the code.

The TLC case that reads its own run holds the same rule through the
same function, `turned_down`. Its script takes the status of its
`mount` once: 1 and 32 print `no mount`, and each other status ends the
script at 97, so a `mount` that a signal ended is no refused mount. It
and the QEMU case ask for the end and the line together: 0 with the
line of the kept entry is the success, and 0 with `no mount` is said as
not run.
