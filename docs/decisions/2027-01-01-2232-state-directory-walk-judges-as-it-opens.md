# 2027-01-01. The state-directory rule judges each entry as its walk opens it, and what follows the walk acts on the directory it judged, with the kernel's own resolution beside it

The walk of the state-directory rule (`judged_walk` and
`Trusted::private` in `crates/kestrike/src/bind/binder.rs`) has its
check judge an entry on the descriptor it opened for that entry before
it opens a child of the entry or reads a link's text. A refusal names
the first entry on the way from the root that fails the rule, and the
walk opens nothing behind it. For a relative path the way runs from the
root through the working directory's ancestors: the walk takes the
working directory's text and judges each of its entries, and it does not
hold the working directory itself.

An entry whose descriptor reports the process file system's type, or
whose name or resolved path begins with `/proc`, is refused as
`PathFault::Proc` ahead of its owner and mode, on every entry of the
rule. A step of the walk that failed is returned with its error ahead
of that judgment: a spelling says nothing of an entry the walk could
not examine. `Trusted::canonical_outside_proc`,
`Trusted::judged_outside_proc` and `private_canonical_outside_proc` are
gone, and their callers take `Trusted::canonical`, `Trusted::judged`
and `private_canonical`.

The walk returns the descriptor it ended at, and each caller that acts
behind the walk acts on that descriptor:

- The owner loaders (`read` and `read_entry` in
  `crates/kestrike/src/host/config.rs`) read their file as the entry of
  the judged directory under the path's last component.
- `prepare_state_dir` makes each missing level as an entry of the
  directory above it that it holds and judged (`Trusted::made`):
  `mkdirat`, a sync of that directory, an open of the level with no
  link followed, and the rule on that descriptor before the next level.
- `make_state_dir` makes its one level the same way, below the
  directory its walk of the parent ended at, and still makes no level
  above it.
- `admit_state_dir` reads the kind of the entry its walk ended at.
- The inspector's word (`record_reads` in
  `crates/kestrike/src/bind/record_reads.rs`) reads the record below
  the directory its walk judged.

The kernel resolves the spelling once beside the walk (`followed` in
`binder.rs`). The walk reads each link's text itself and opens each
name alone, so it passes a spelling that the kernel declines: one
through a link on a mount with `nosymfollow`, one longer than the
kernel takes, one with a `.` behind a directory the caller may not
search. The callers once opened or made by the spelling, so the
kernel's answer was theirs. The loader asks `followed` of the whole
path with no link followed at its end and refuses a declined path as
`Open`; the preparation asks it of the nearest existing ancestor ahead
of anything it makes; the hosted start asks it of its directory, as it
did through a copy of its own, and the inspector's word of its
directory, which it once opened by its path. The kernel's answer only
turns away more. What a caller reads or makes comes from the judged
descriptor, and a path the walk refuses stays refused where the kernel
resolves it.

A preparation, a making and an admission close the same way (`stands`):
the walk of the whole path, the kernel's resolution of it, and a
directory at the end of each. The walk admits a private regular file by
its owner and mode, so its success alone does not say that a directory
stands.

A level is made where the kernel would make it. A level spelled with a
`.` behind its name is walked by its path and made by nobody
(`made_name`), and a level that stands by the time it is made and whose
walk cannot be completed, as a link with no target, fails as its
creation does.

The invariant: no other user can give a name on the way to the state
directory, or the name of a file the loaders read in it, to another
entry between the rule's judgment and the act that follows it.

Reason: a walk that judged behind the whole resolution opened entries
below one the rule refuses and named the deepest failing spelling, so a
path through `/proc/self/root` was refused under the link's name, and
two entries of one rule differed in what they refused. The loaders, the
preparation, `make_state_dir`, `admit_state_dir` and the inspector's
word judged by the walk
and then opened, made or read by the path, so a directory that took an
ancestor's name between the two received the act. Acting below the
walk's directory alone let in what the kernel's resolution of the
spelling had turned away.

What changes for a caller:

- A path that fails the rule at several entries is refused by the
  shallowest, and a path whose walk cannot be completed is refused by a
  shallower entry that fails the rule. The public entries give `Proc`
  where they gave the type `0x9fa0`.
- A preparation over a spelling that the kernel declines is refused
  with the lookup's error, as `StateDirFault::Unexamined` of the
  spelling it asked. Made by the path, the same preparation ended with
  the creation's own error: `EEXIST` for a link that stands at the end,
  and the `mkdir`'s lookup error for a missing level below a link.
- A directory renamed away behind the walk keeps the act. A loader
  reads the judged directory's file and the inspector's word its
  record, where each read what the directory that took the name held,
  and a preparation or a making puts its levels in the judged
  directory. Where the path leads elsewhere by then, the levels stand
  in the judged directory and the call is refused at its close.
- `admit_state_dir` refuses where the entry its walk ended at is no
  directory, also where the path names a directory by then.

No path that the rule refused is admitted.

This changes, in the entry of 2026-12-15 in `docs/DECISIONS.md` that
opens "An owner's configuration is a file of `key=value` lines", the
reading that the loader opens its file by the path behind
`bind::private_state_dir`. It changes, in the entry of 2026-12-24 that
opens "`kestrike-bind` makes at most the last component of its state
directory", the sentence on what `make_state_dir` and `admit_state_dir`
do: the one `mkdir` by path is a `mkdirat` below the held parent, and
the admission reads a kind beside the path rule. The soak's
`owner_lock_on` keeps its read of the mount table ahead of the walk and
its two wordings of a refusal.

Not shown: no case runs on a mount with `nosymfollow`; a stand-in of the
test build answers for the kernel as such a mount does. The cases on a
renamed parent change the tree at a point the test build gives at the
walk's end, and no case shows a second process winning that window. On
a host where `/proc` is no process file system the refusal by the text
`/proc` is reasoned from the check and held by no case of its own. The
case over a FUSE mount runs its body only where a user namespace may
mount one.

Limits:

- A relative path's working directory is walked by its text and not
  held.
- For a path that ends in a link whose text is `.`, the entry judged
  last is the link, and the directory returned is the one that holds
  it, which the walk judged ahead of the link.
- `/proc` is told by type only where the descriptor's file system
  answers `fstatfs` as the process file system does.
- Where a sync of a made level fails and the removal of the level fails
  as well, the level stands with no sync of its name, and a later call
  takes it as standing.

Rejected:

- The walk alone, with no word of the kernel. It reads a key file and
  makes a state directory through a link on a mount whose owner set
  `nosymfollow` to have no link followed.
- The kernel's resolution alone, by an open or a `mkdir` of the
  spelling behind the walk. It acts on whatever the spelling names by
  then.
- `openat2` with its resolve flags in the walk's place. The walk judges
  each entry between its open and the next step, which one call of the
  kernel's resolution does not give.
