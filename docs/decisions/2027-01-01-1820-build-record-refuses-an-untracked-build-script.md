# 2027-01-01. `build-record write` refuses an untracked `build.rs` beside a tracked manifest

`build-record write` refuses a checkout in which a `build.rs` that the
index does not track stands beside a `Cargo.toml` that the index tracks.
It reads this with the checkout's commit and its tracked files, ahead of
the builds and again behind them. The refusal is one of exit 1: a line
that opens with `refused:`, and no record. This adds to choice (3) of
the entry of 2026-12-30 under "Failover rollout" in
[Decisions](../DECISIONS.md) that opens "The tool `build-record write`
makes one release build of the seven programs a release ships"
(BUILD-RECORD). Every word of that choice stands.

Reason. Cargo compiles and runs a `build.rs` that it finds at the root
of a package whose manifest names no build script, and the manifests of
`kestrike-aws` and `kestrike-reconciler` name none. The two reads of
choice (3) compare the tracked files with the commit, by
`git status --porcelain --untracked-files=no`, which lists no untracked
file. A `build.rs` laid at such a root, one that Git ignores among them,
became source of the build, and the record named a commit that does not
hold it.

The read is of the index and of the file system, and of no ignore rule.
`git ls-files -z` with the two names as glob pathspecs gives each
tracked `Cargo.toml` and each tracked `build.rs`. For each manifest
whose directory tracks no `build.rs`, the run asks whether an entry
stands at that name, a link not followed. A directory with no tracked
manifest is no crate's root to this read, so an untracked `build.rs`
elsewhere passes. The refusal's line names no path: no line of the tool
holds a byte that Git printed, apart from a commit's name.
`git status --porcelain --ignored` lists the file.

Limits. The read covers the one name that Cargo takes with no word of
the manifest, and it parses no manifest: it refuses an untracked
`build.rs` also beside a manifest that names another build script, as
that of `crates/no-python` names one, where Cargo would not run the
file. It does not cover an untracked file that a build script reads,
which the help lists among what a record does not show; a file of a
package outside the checkout; or a file that is laid and removed again
while Cargo runs.
