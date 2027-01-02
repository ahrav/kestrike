# 2026-12-31. Restate the lay's file in the io2 seal's table of later digests

The table `LATER` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/io2_journal/sealed_tests.rs`
restates `crates/kestrike-tools/src/tools/baseline_executor/overlay.rs`
at the digest of its bytes behind the change that has a patch of an
overlay state each file it changes, and
`verification/measurement/targets/workload-io2.json` keeps every byte.
This changes the value that the table accepts for one of its rows:
the case passes `overlay.rs` at the SHA-256
`b021ebe625d621c707996eb11565f5f4caf3f795877a41c6e72b2837890fcae3`
alone, where it passed
`ba38a3a0bd4f55fec4ff07d9f501485ba79927f0c16c58a77b99e6f7ea4f5390`.
It replaces that digest in the entry of 2026-12-30 in
[Decisions](../DECISIONS.md) that opens "The table `LATER` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/io2_journal/sealed_tests.rs`
holds 18 rows", by which the table gained the row. The table's other
rows and the entry's other sentences stand.

The same change restates a second row, that of the kind's recipe
`crates/kestrike/src/storage/device/spdk/hardware_tests/cell/start-commit-recipe-io2.md`:
the case passes it at
`5dbfcbb21b971149b9e492eff3ff2df97bcf221504e4be6cddb6c2a3a33f0d6f`
alone, where it passed
`d106b9c08d57f1fe2b45d68a3488908f11b4df7c76ebf8631fc5bed068ed2458`.
It replaces that digest among the four rows that
[the decision of 2026-12-30 on the capture arm](2026-12-30-1035-capture-arm-holds-a-hit-s-version.md)
restates; that decision's other rows and its nineteenth row stand.
Reason: the recipe's last sentence said that the start tree of the
kind does not compile the module `io2`, since a case of
`io2/measure_tests.rs` imported a name of the bind module that the
start commit lacks. That case now reads the name through a glob inside
one block, the start tree compiles the module, and the sentence says
again that the module's cases pass there as they pass at `head`.

Reason: the recipe of the cell lays a patch that changes two files, and
the tool `start-form-overlays` lays the patches of that recipe, so the
type `Patch` of `overlay.rs` states a list of files where it stated one.
The case `each_input_the_io2_workload_s_seal_pins_holds_its_pinned_digest`
passes each file of the table at its stated later digest alone, so the
change and the row land together. The overlay of the kind `io2` holds no
patch, so for that kind the lay writes the same files, makes the same
checks and refuses in the same words.
