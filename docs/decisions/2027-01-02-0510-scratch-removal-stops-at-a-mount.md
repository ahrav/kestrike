# 2027-01-02. The tools crate's scratch helper looks at the mount table ahead of each removal and leaves a tree that holds a mount point

The checked scratch helper of the tools crate's test code,
`crates/kestrike-tools/tests/paths/scratch.rs`, removed its directory by
name in two places, the value's drop and `Scratch::removed`. A recursive
removal by name enters a mounted directory and unlinks what stands behind
it before its removal of the mount point fails, so a case that left a
writable bind mount of another tree below its scratch, at an unwinding
for one, lost that tree's files to the drop.

The decision. Both removals go through one entry of the helper,
`removed_under`, which reads the mount table first and unlinks nothing
where the table names a mount point at the scratch's directory or below
it. The drop then leaves the tree in place and says nothing, and
`removed` returns an error that names the mount point. A table that does
not read, that holds no line, that ends inside a line, or that holds a
line whose mount point does not decode to an absolute path counts as a
mount found. Each mount point is unescaped ahead of the comparison and
compared by path components, as bytes, with the made path's resolved
form. Every removal passes the look: the entry holds one removal and no
road to it beside the look. `released` and `disowned` remove nothing and
stay as they were.

The refusal is every value's whose directory encloses the mount point. A
suite's value around a row's directory leaves its tree while a mount
stands below the row's, whether the row's value still holds its path or
gave it up through `disowned`. The guide's advice
(`docs/agents/tools.md`, the rules for a tool's cases) says so and still
asks a case to unmount ahead of the removal and to give the path up where
the unmount fails.

Four choices, each with its reason:

- The rule is written again in the helper's own text, beside the one in
  `crates/kestrike-reconciler/src/fixture.rs`. Reason: the helper's text
  is compiled by two builds and names no path of either, so a function
  it calls is supplied by each includer. The library's modules that
  could supply one (`crates/kestrike-tools/src/ownership.rs`,
  `crates/kestrike-tools/src/paths.rs` and
  `crates/kestrike-tools/src/process.rs`) are frozen paths of the chaos
  contract, the
  reconciler is a crate the tools crate has no dependency edge to, and
  the tools crate's other readers of the mount table read a device
  number, a mount ID or the entries at `/proc`, and no mount point
  against a root.
- The table is the removing thread's, `/proc/thread-self/mountinfo`.
  Reason: a removal resolves its path in the mount namespace of the
  thread that runs it. It is the process's table wherever the threads
  share one namespace.
- The look stands ahead of every removal, of an empty directory too.
  Reason: a directory can itself be the mount point, and its listing is
  then the mounted file system's, so a directory that lists as empty
  shows nothing about a mount.
- On a host that is not Linux a removal is the removal by name. Reason:
  such a host serves no mount table the helper knows, no case of the
  crate mounts there, and the crate's cases keep running on it.

What the look does not show: a mount made between the read and the
removal, as another thread of the process can make one. Nothing is built
for it. Three more roads are not held. A table cut at the end of a line
with no error reads as a whole one. A stand-in at the table's name, as a
file bound over it, is read as the table. A mount over a directory above
the scratch puts another tree at the made path, and the helper removes by
that path and holds no identity of its directory.

The cases. The library's cases of `removed_under` hold the rule over a
mount table handed in as bytes, on every host and in every lane: the
escapes, a scratch made through a link, a sibling whose name begins with
the scratch's name, the scratch's own directory, and a table that does
not read or parse or that is cut inside a line. Four
cases of the `tools` test target
(`crates/kestrike-tools/tests/paths/mount.rs`) bind an outside
directory below a scratch in a user and mount namespace of their own and
read the outside file behind the drop, behind `removed`, behind a drop at
an unwinding and behind an enclosing value's drop. Where `unshare` makes
no such namespace they take their `not run` path, which
`KESTRIKE_REQUIRE_BODY` turns into a failure. `MOUNT_CASE` of
`scripts/rust-lane.sh`, a frozen path, does not list them, so the
workspace lane's held suite passes them without their bodies and no lane
runs those bodies.
