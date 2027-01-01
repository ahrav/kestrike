# 2026-12-31. The two forms of the io2 duties' host calls hold two more functions, `released` and `end_checks`

`crates/kestrike/src/storage/device/spdk/hardware_tests/io2_duties/host_form.rs`
and `host_form.start.rs` beside it hold `released`, which turns the
fencer's `Release` into the driver, the command table that still holds
it, or neither. Each form names every variant of its own tree's type. This
tree's has two for a release with no driver, `Unconnected` and `Refused`,
and the start commit's has `Unconnected` alone.

They hold `end_checks` as well, for an owner that could not drain and stays
with the rig. While such an owner is kept, each thread on which it checks
bodies apart from its own turns on its CPU. This tree's form has the owner
check on its own thread alone, which ends those threads. The owner refuses
that while a check of a fill is out or its verdict is not taken, and the
tenure then turns it at its last reading, up to 200 turns, so that it takes the verdict. The threads run on for as long as the process lives only where a job is still out behind those turns. The start form does
nothing, since the start commit's owner has no such thread.

This adds to the entry of 2026-12-26 under "What is committed" in
[Decisions](../DECISIONS.md), amended on 2026-12-29, that opens with the
path of `host_form.start.rs`. That entry listed seventeen functions, and
with these two there were nineteen. There are eighteen since `watermarks` went with the marks that `host` answers. Its other sentences on the two forms hold
for both as well.

Reason: the module is laid over both trees, and `tenure.rs` is one file on
both. Its two arms for a release with no driver named no variant, so a
variant that comes to `Release` later would have fallen into them with no
word of the compiler, whatever it leaves of the driver. In the form file the
match is whole on each tree, and such a variant fails the build of the form
that lacks it. The call that ends the threads of the checks is one that the
start commit's owner lacks, so it stands in the form file as well.
