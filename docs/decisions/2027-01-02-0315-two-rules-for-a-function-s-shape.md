# 2027-01-02. The proof of a quiet controller reads a function's shape by a stricter rule than the network function's proof, and waits for Transactions Pending in the capability that rule judged

`crates/kestrike/src/native/pci.rs` holds two rules for a function's
capability list. The proof of a quiet controller
(`storage/device/spdk/quiet.rs`) takes the stricter one, through `Shown`: one
sample of the status word that is not all ones, one walk, and a PCI Express
capability whose Device Capabilities and Device Status lie whole below
`0x100` with no other entry of the list beginning inside them. The network
function's proof (`quiet_port.rs`), a port's open and stop, `shown_stopped`
of `native/dataplane.rs` and the resets of `native/ena_reset.rs` take
`Command::flr` and `Command::no_request_pending`, each a walk of its own with
none of those bounds.

Reason: the controller's proof goes on only behind a reset bit that reads
clear, opens the device file behind it, where the kernel may attempt a reset,
and lifts the mark behind Transactions Pending read clear; a word that is no
field of the capability can read clear in both. The looser rule stands for
the others because the network function's proof asks the bit set and is
refused where a walk finds no capability, and because this decision changes
no answer of a stop or a reset. What those readers make of a list that reads
badly is decided apart.

What this closes: step 7 walked the list again by the looser rule, so a list
that read otherwise behind step 3's open led it to another word than the one
step 2 had bounded. `Shown` keeps the place that step 2 judged; step 7 reads
the id there once more, then Device Status there alone. Step 2 refuses a
capability with another entry inside its two registers, each refusal says
what was read, and a `const` block of `quiet_tests.rs` fails the build where
a host's controller gives a bare `Command`.
