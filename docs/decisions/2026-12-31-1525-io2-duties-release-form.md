# 2026-12-31. The two forms of the io2 duties' host calls hold an eighteenth function, `released`

`crates/kestrike/src/storage/device/spdk/hardware_tests/io2_duties/host_form.rs`
and `host_form.start.rs` beside it hold `released`, which turns the
fencer's `Release` into the driver, the command table that still holds
it, or neither. Each form names every variant of its own tree's type. This
tree's has two for a release with no driver, `Unconnected` and `Refused`,
and the start commit's has `Unconnected` alone.

This adds to the entry of 2026-12-26 under "What is committed" in
[Decisions](../DECISIONS.md), amended on 2026-12-29, that opens with the
path of `host_form.start.rs`. That entry stays as it is: it counts
seventeen functions and lists them, and with this one there are eighteen.
Its other sentences on the two forms hold for `released` as well.

Reason: the module is laid over both trees, and `tenure.rs` is one file on
both. Its two arms for a release with no driver named no variant, so a
variant that comes to `Release` later would have fallen into them with no
word of the compiler, whatever it leaves of the driver. In the form file the
match is whole on each tree, and such a variant fails the build of the form
that lacks it.
