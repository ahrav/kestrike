# 2026-12-31. Restate the lay's file in the io2 seal's table of later digests

The table `LATER` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/io2_journal/sealed_tests.rs`
restates `crates/kestrike-tools/src/tools/baseline_executor/overlay.rs`
at the digest of its bytes behind the change that has a patch of an
overlay state each file it changes, and
`verification/measurement/targets/workload-io2.json` keeps every byte.
This restates one of the table's 18 rows and changes none of its rules.

Reason: the recipe of the cell lays a patch that changes two files, and
the tool `start-form-overlays` lays the patches of that recipe, so the
type `Patch` of `overlay.rs` states a list of files where it stated one.
The case `each_input_the_io2_workload_s_seal_pins_holds_its_pinned_digest`
passes each file of the table at its stated later digest alone, so the
change and the row land together. The overlay of the kind `io2` holds no
patch, so for that kind the lay writes the same files, makes the same
checks and refuses in the same words.
