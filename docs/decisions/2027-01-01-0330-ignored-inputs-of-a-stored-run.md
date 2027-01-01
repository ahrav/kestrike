# 2027-01-01. An ignored input of a package keeps a stored run from crediting a row

A stored lane run credits a row for the commit that its `commit.txt` names.
The lane wrote that record with any file under `crates/` that Git ignores in
place, and `verify-receipts row` asked for untracked entries under
`crates/<name>/src` alone. Cargo builds a package from more than `src`.

Both now hold a package to four names of its directory `crates/<name>`: `src`,
`tests`, `Cargo.toml` and `build.rs`. An entry at or under one of them that Git
does not track, an ignored one among them, keeps the lane from writing
`commit.txt`, fails a lane that gains it during its run, and is exit 2 of
`row`. The names stand in `INPUTS` of
`crates/kestrike-tools/src/verify_receipts/row.rs` and in the array
`package_inputs` of `commit_changes` in `scripts/rust-lane.sh`, and one case
holds the two equal.

Reason: a row of the job `workspace` that names an integration test, by
`--target <target>` with its source at `crates/<name>/tests/<target>.rs`, could
be credited for a commit that does not hold that source. The file was ignored
and stood in the checkout, so the lane built and passed it, and neither the
record nor the judge named it. The workspace's members are `crates/*`, so an
ignored directory there with a manifest joins the lane's build, and Cargo runs
a `build.rs` that it finds beside a manifest. A run from a clean tree was not
open to this, since its copy holds the commit's files alone.

No row was credited by such a test. Of the 50 rows that
[the credit of the two ledgers](2026-12-31-2105-ledgers-credited.md) raised,
the job `workspace` judges 37. They name the library or a unit target of
`crates/kestrike`, or a record whose cases stand in its modules `storage` and
`net`, and each of those sources stands under `src`. That package tracks its
own manifest and build script. No record says whether an ignored manifest or
build script of another package stood beside those runs.

What a caller sees: a lane whose checkout holds such an ignored file writes no
`commit.txt` and names the file, where it wrote the record before. An ignored
file beside the four names, a package's `target` directory among them, changes
nothing.

Limit: two kinds of file that no commit holds still reach a stored run unseen.
One is the source of a target that a manifest places outside `src` and
`tests`, as `crates/kestrike/benches/end_to_end/` is. The other is a file that
a build script reads.

This replaces the limit of the second point of the entry of 2026-12-28 on a
lane's commit in [the decisions page](../DECISIONS.md) for these four names.
Outside them an ignored directory is still counted by its own name and not for
what it holds.
