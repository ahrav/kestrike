# 2027-01-01. A lane builds into a directory of its checkout, and a run's summary is printed from a checkout of the run's commit

**The directory.** `target_dir` of `scripts/rust-lane.sh` names the
target directory of a lane by the host's CPU, the pinned stable
toolchain and the checkout: the path of its top, the inode of that
directory and its birth time.

Reason: Cargo takes a unit as built where it is newer than its sources,
whichever checkout they stand in. In one directory for all checkouts, a
lane in a second checkout whose files are older than the first one's
build compiled nothing, ran the first one's tests and wrote a receipt
for the second one's commit. A package that reads `CARGO_MANIFEST_DIR`
was no exception, and neither was the output of a build script. With
the path alone in the name, a checkout that takes the path of another
one met the same.

What was weighed against it:

- **One directory with a record of who built there last.** Where that
  was another checkout, the lane would give its own sources a new time.
  It keeps the third-party packages built, which are a small part of the
  compiler's time, and the workspace's own crates are built
  again in either form. It needs a lock for the length of a lane, a
  record that a kill cannot leave wrong, and new times on every tracked
  file, and a checkout whose script does not know the record builds
  there and leaves it wrong.
- **`cargo clean --workspace` in the place of new file times.** It
  leaves the units of the release profile, and it needs the same lock
  and record.
- **Cargo's `{workspace-path-hash}` in the build directory's name.** It
  builds as much anew, and the finished programs still share one place.
- **A directory below the checkout's `target`.** The checkout step of a
  hosted job cleans it, so each job would build from nothing.

<!-- figures: tool-time -->
In one build of the workspace's tests from nothing, without those of its
two largest crates, the third-party packages took 254 of 2,285 compiler
seconds.

The cost is a build from nothing in each new checkout and a directory
that stays when the checkout goes. No lane removes it: the guide says
that the whole of `$HOME/.cache/kestrike-target` is a cache.

**The summary.** `lane-summary report` holds a run to the checkout that
prints it, ahead of every line of the run: by `commit.txt`, which a lane
writes ahead of its first build, and for `quint` by the revision in its
judge's receipt. A run of another commit gets a red heading, both
commits and exit 1. Where a run recorded no commit, the line that names
the checkout's says so.

Reason: the summary printed the checkout's commit over a stored run of
another one, which then read as credited at that checkout's commit. The
run's commit in that line would not do: the descriptions in a lane's
lines come from the checkout's own inventory.

A report of the test selection is held to the lane that is asked for in
the same way, by the selection that the report names. The pull-request
search and the nightly one keep their reports under one name, and a saved
report of the first read as credited within the bounds of the second.
