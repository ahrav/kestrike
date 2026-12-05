`verification/artifact-maps.json` holds the key `rust_imports` on no entry.
Its `Kani harness` and `Loom model` entries name the lists
`verification/kani/subjects.json` and `verification/loom/subjects.json`
under `listed_in`, each list is an artifact of a kind of its own
(`Kani subjects`, `Loom subjects`), and `scripts/subject-lists.py write`
makes both from the map and from each file's imports. A case of
`scripts/test-agent-hooks.py` refuses a list that differs from what `write`
gives. The program stands under `tools` as `subject list check`, and the
workflow, whose job is that check's one caller, holds the two kinds and a
row of `ARTIFACT_MAP_STARTS`. Reason: the map's reader takes the files that
a harness proves from a list of the repository and refuses a map with the
key, so the key left both entries; with a list on the harness entry alone, a
file that only a Loom model imports would stand in no class. A list written
by hand goes stale with the first import that changes, and nothing would
fail, so a program writes the lists and CI holds them to it. The check is a
case of a file that the `comment-policy` job already runs, as the entry of
2026-12-03 19:50 chose for the map's own check, so it needs no rule of the
pre-push hook, and `AGENTS.md` gains no line: the refusal names the command.
The program applies the rule by which the reader named a harness's files
before: the module files that the imports resolve to, and the files below a
module whose item is imported. That rule reads text, so it names more files
than a harness proves and misses a path that a macro builds; it is kept so
that the change moves no file out of its class. In these shapes the
program reads a file otherwise than the reader did, and a case of
`SubjectLists` holds each. A declaration below a comment that holds the
word `use` gives its paths, which the reader lost. One `super` in the
`mod verification` block of `src/lib.rs` or `src/main.rs` names a module of
the crate's root, which the reader looked up below a module `lib` or
`main`; beside that, every run of `super` in a root file, in its block
or read whole, is counted as the reader counted it, so two `super` in the
block still name a module of the root. A
module written as a raw identifier, `crate::r#type::go()`, gives `type.rs`,
and `r.rs`, which the reader took for the path cut at the mark, leaves the
row. A block ends at the brace that closes it, not at a brace in a comment
or a literal, so it holds the paths behind a brace that ended the reader's
block too early and lacks those the reader took where its block ran on. A
module whose name starts with the word `verification`, and the words
`mod verification` in a comment or a literal, are no block: where the block
stands behind them the file is read from the block, and a file with no
other such words is read whole and gives more paths than the reader's
block. No harness and no model of the tree has one of these shapes, so the
lists equal what the reader's rule gives on every row. The lists stay as the
imports give them. Eight files that a harness's or a model's row named by a
path in its own text, and by no import, stand in no list:
`crates/kestrike/src/failover/fixtures/volume-v2.rec`,
`crates/kestrike/src/failover/fixtures/volume-v3.rec`,
`crates/kestrike/src/failover/fixtures/volume-v4.rec`,
`verification/kani/expected.json`, `scripts/test-judge-kani.py`,
`tla/Identity.tla`, `verification/genmc/expected.json` and
`verification/rc11/expected.json`. Each of the eight stays selected by the
harness's own row in the class `named by`, no file leaves its class, and a
second source in `scripts/subject-lists.py` would repeat that row. The Loom
list stands in a directory of its own, `verification/loom/`, since each
checker's declarations stand under its own directory and
`verification/kani/` is the Kani checker's.
