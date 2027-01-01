# 2027-01-01. An ignored input of a package keeps a stored run from crediting a row

A stored run of the `workspace`, the `loom` or the `tlc` lane credits a row for
the commit that its `commit.txt` names.
The lane wrote that record with any file under `crates/` that Git ignores in
place, and `verify-receipts row` asked for untracked entries under
`crates/<name>/src` alone. Cargo builds a package from more than `src`.

Both now hold a package to four names of its directory `crates/<name>`: `src`,
`tests`, `Cargo.toml` and `build.rs`. An entry at or under one of them that Git
does not track, an ignored one among them, keeps the lane from writing
`commit.txt`, fails a lane where it is present at a later check, and is exit 2 of
`row`. The names stand in `INPUTS` of
`crates/kestrike-tools/src/verify_receipts/row.rs` and in the array
`package_inputs` of `commit_changes` in `scripts/rust-lane.sh`, and one case
holds the two equal.

Reason: a row of the job `workspace` that names an integration test of the
judged commit, by `--target <target>`, could be credited for a result that
leans on a file which no commit holds: a test under `crates/<name>/tests` reads
a fixture there that Git ignores, or the package's ignored `build.rs` sets what
the test is built with. The lane built and passed the test with the file in the
checkout, and neither the record nor the judge named it. The workspace's members are `crates/*`, so an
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
nothing, but for a separately listed `.cargo`, `.gitattributes` or `.gitignore`,
as before; a folded directory hides what stands in it.

The lane checks the names that Git lists. `row` also refuses a warning of Git's
listing and, at or under the four names, three kinds of entry, in its own
checkout: one that is no regular file, no directory and no link, one named
`.git`, and a link to a directory, tracked or not, below whose path Git lists
nothing. It refuses such a link at a package's name and at `crates` too. An empty
directory counts for neither side. The repository tracks no link.

Limit: a file that no commit holds still reaches a stored run unseen by other
paths. They include the source of a target that a manifest places outside
`src` and `tests`, as `crates/kestrike/benches/end_to_end/` is, a file that a
build script reads, a file that a tracked source includes and one that a test
opens while it runs. Each side looks at the checkout at its checks, so a file that enters and
leaves between two of them is not seen. The lane hands Git the four paths of each
directory under `crates` as words, so a checkout with many thousands of departed
packages gets no record: a right run is then not credited, and no wrong one is.

This replaces the limit of the second point of the entry of 2026-12-28 on a
lane's commit in [the decisions page](../DECISIONS.md) for these four names.
Outside them an ignored directory is still counted by its own name and not for
what it holds.
