# 2026-12-31. The reconciler's guard compares each input with the entry at the watermark's displaced name

This stands beside the entry of 2026-12-24 in [Decisions](../DECISIONS.md)
that opens "`init` and `run` open each input file by one walk over held
descriptors (ONE-WALK". That entry names the entries of the locked state
directory that the guard compares each input's file with
(`LockedState::writes` of `crates/kestrike-reconciler/src/state.rs`) as
`watermark`, `watermark.tmp`, `status.json`, `status.sealed` and the two
staged status names. `LockedState::writes` compares a seventh name,
`watermark.displaced`. The entry of 2026-12-24 stays as it is written, and
this entry records the name.

For each of the seven names the guard makes two lookups in the held
directory, one of the entry with no link followed and one of the file that
its resolution ends at. It refuses an input whose file is either one, by
device and inode number, with the line of an input in the state directory
and exit 2, ahead of the sweep and of the reload.

Reason: the displaced name is one the service writes. A reload of the
watermark links its copy at that name, or moves its conversion's file
there, exchanges the name with `watermark` and unlinks the entry the
exchange left there, and ahead of its link it unlinks an entry there that
it takes for a stopped reload's copy (the entry of 2026-12-26 on the
reload). An input that is the same file as the entry at
`watermark.displaced`, as a hard link to it outside the directory or a bind
mount of it at the input's path is, passes no state directory in either
walk, so the comparison of the walks' directories does not refuse it.
Without the name in the guard, such a start ended at the reload instead,
with exit 4 and the record writer's line, which tells the operator to move
aside an entry that is one of the service's inputs.

A lookup of one of the names that fails otherwise than by finding nothing
refuses no input: it is a fault of the state directory. A loop of symbolic
links at `watermark.displaced` fails the lookup that follows the link with
`ELOOP`, and the guard returns `StateError::Entry` with the name and that
error. The start ends at exit 4 with the line
``state directory <path>: the entry `watermark.displaced` could not be compared with the input files: Too many levels of symbolic links (os error 40)``,
and the links stand as they stood. A link there whose target is missing
leads to no file and passes.

Limits: the case
`an_input_that_is_the_file_at_the_watermark_s_displaced_name_is_refused` of
`crates/kestrike-reconciler/src/aliased_inputs_tests.rs` holds the refusal
of a hard link. The loop's `StateError::Entry` is read from the code, which
looks every name up by one loop; the case of a loop lays it at `status.json`
and none lays one at the displaced name.
