# 2027-01-02. Changes to what the receipt verifier checks

Each part below is one change to what `verify-receipts` checks, under the
entry of 2026-11-27 on what a port keeps, and says
which entry of [the decision record](../DECISIONS.md) it changes. Every
entry named here stays as written. Where the code does not keep a sentence
of one, the part says so under the words NOT KEPT, with one input, what the
code does on it and the case that holds it.

## A receipt's place

This changes the entry of 2026-12-24 that opens "`verify-receipts row`
takes its receipt's place behind its own words and tells the closed
directories by their identity as well as by their names".

**An identity has three answers.** Item (2) of that entry holds a place
outside the closed directories "by the resolved names, as before, and by
the device and the inode of the place, of its directory and of each
directory above it". `told` of
`crates/kestrike-tools/src/verify_receipts/row_receipt.rs` reads an
identity as read, as absent or as not read. An entry that does not stand,
as a place that holds no file yet or a closed directory that was not made,
is passed over. Every other failed read ends the placement as the system's
fault with the path that failed, ahead of every removal: in `above`, in
`holds`, in `holder`, which `placed_by` and `Place::enclosed` share and
which compares every resolved name ahead of the first identity, and in
`Place::led`, which reads each identity once through the placement's
reader. At the run's end the same faults leave no receipt, and a closed
name that does not resolve is one of them. Reason: a failed read was taken
for a directory that is not above the place and for a closed directory
that holds nothing, so under a second mount of the lane's evidence one
failed read let the placement remove a file of the evidence.

**A removal that fails is said.** Item (1) of that entry says that a run
that takes the place and ends at a later step "leaves no file there, as
before". The removal at the run's end is the one that stood.
NOT KEPT: a receipt's directory that lets no entry be removed once the
receipt stands at its name; the run ends at exit 2 and its refusal says
that the file was not removed, with the path as it was given
(`Place::kept`); case
`verify_receipts::row_receipt_tests::a_receipt_that_cannot_be_removed_again_is_said_with_the_path_as_given`.
Reason: the removal's result was dropped, and the refusal said that the
run leaves no receipt.

What a caller sees: a place whose side, or a closed directory, holds an
entry whose identity cannot be read is exit 2 with the system's error and
the path, and its file stays.

Limits. The two of that entry stand: a second mount of a directory below a
closed one, and a mount that gives the tree a device of its own, are not
seen. The placement judges the place ahead of its open of the receipt's
directory, so a directory that comes to stand at that name between the
judgment and the open is the one the run holds and clears. The run reads
nothing between its clearing of the place and the receipt's move, so a
file that another writer puts at the name there is replaced by the
receipt, and removed with it where the run then ends without one.
