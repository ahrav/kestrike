# 2026-12-31. The selector credits the keyops replay constant as one whole test path

`bash scripts/tool.sh select-tests check` credits the constant `REPLAY_TEST`
of `crates/kestrike-tools/src/quint_check/keyops.rs` with the test that the
driver's replay runs only where one test path is the literal's whole content,
the bytes between its quotes. Any other path in the literal is one that no
command explains. The check refuses it as such where the library's target
builds a test at or below it, and it answers for no keeper.

This replaces one statement of the entry of 2026-12-21 in
[Decisions](../DECISIONS.md) that opens "`bash scripts/tool.sh select-tests
check` judges each path": "The reader takes a path in it as a name alone and
gives it a fixed reach, a test's whole name on a command of the kernel package
that selects the library's target, which is how the driver's replay runs it."
The reach is the same, and a path has it as the whole literal alone. What that
entry says of a filter above a keeper and of a `cargo test` command in the
literal holds as before: both are refused, the second as a path that no
command explains.

Reason: the driver hands the constant to the test executable as one word
behind `--exact`, which matches a test's full path. The check took each path
that it found inside the literal, so a literal with text or a blank beside the
name gave the test's keeper the witness of a replay that selects no test.

One limit stands: the check compares the literal as the source writes it and
decodes no escape.
