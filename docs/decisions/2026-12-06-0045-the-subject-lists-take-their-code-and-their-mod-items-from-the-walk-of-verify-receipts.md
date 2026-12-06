`scripts/subject-lists.py` holds no lexer and no reading of a `mod` item of
its own. It loads `scripts/verify-receipts.py`, as `scripts/rust-lane.sh`
loads `scripts/select-tests.py`, and takes from it the code of each text
(`rust_views`) and each step from a `mod` item to the files that the item
names (`module_names` and `module_steps`, on which `module_walk` now stands).
The program keeps what the walk does not answer: which modules a file is, for
a harness that no root reaches too, the `mod verification` block, the `use`
trees, the qualified paths, the count of `super`, the files below a module
and the test modules. Four reads change in the walk itself, and so for
`regression_gap` of the intake as well, each with a case that failed first in
`scripts/test-verify-receipts.py` and in `scripts/test-agent-hooks.py`.
A name is read as rustc reads an identifier, a combining mark included, and
compared in NFC. A `mod` item in a fn body, a `macro_rules!` arm or any brace
block that is no inline module declares no module. A block or a file that
opens with `#![cfg(any())]` or `#![cfg(false)]` declares nothing. Two items
of one name under two conditions each name their files. The walk also reads
a `path` value as a raw string, inside `cfg_attr` and on an inline block,
which the lists' reading did and the walk did not, and the lists follow an
`include!` of a file, which the walk did and the lists' reading did not. One
read changes in the program's own rule: a file that the by-name role of a
twice-named file reaches is weighed in turn for a module of its own name,
until a round adds none. This entry amends
`docs/decisions/2026-12-05-2002-the-subject-lists-read-a-file-as-code-and-take-a-file-s-module-from-its-mod-item.md`
in three sentences: the pass over comments and literals is the shared one, a
segment of a path runs past a combining mark too, and an item is read where it
opens a line behind its attribute lines, as rustfmt writes it and as the
`rust-format` job holds every tracked Rust file. No row of
`verification/kani/subjects.json` or `verification/loom/subjects.json` moves,
and the small tree of `SubjectLists` keeps its 42 rows. The map's `judge`
entry gains no list kind: the load is one for a reader of code, as the loads
of the lexer of `scripts/judge-rc11.py` are, and the `comment-policy` job
holds both lists to the program on every pull request, so a change to the
walk that moves a row fails there. Reason: the repository stated three times
how rustc takes a `mod` item to its file, and each review of the lists found
one more shape in which the third statement and its lexer differed from
rustc. Four of the five shapes were faults of the shared walk as well, where
a test ID of an intake row is taken to its file, so the cure belongs there
and the lists follow it. `item_index` read a file in time square in each run
of blank lines, which a walk of every crate could not afford; `item_matches`
gives the same matches in the same order, and the check of the lists takes
the time it took.
