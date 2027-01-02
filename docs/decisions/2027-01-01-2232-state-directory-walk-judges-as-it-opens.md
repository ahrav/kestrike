# 2027-01-01. The state-directory rule judges each entry as its walk opens it, and what follows the walk acts on the directory it judged, which the kernel's own resolution is held against

The walk of the state-directory rule (`judged_walk` and
`Trusted::private` in `crates/kestrike/src/bind/binder.rs`) has its
check judge an entry on the descriptor it opened for that entry before
it opens a child of the entry or reads a link's text. A refusal names
the first entry in the order of resolution that fails the rule, and the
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

The walk returns the descriptor it ended at, and these callers act on
that descriptor where they acted by the path:

- The owner loaders (`read` and `named_in` in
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

The kernel resolves the spelling once beside the walk, to a pin that
opens nothing (`followed` in `binder.rs`), and a caller that goes on
with the walk's descriptor holds that pin against it (`reached`): the
two are one place, of one mount, device and inode (`Place` in
`crates/kestrike/src/bind/held_directory.rs`), or the call is refused.
The walk reads each link's text itself and opens each name alone, so it
passes a spelling that the kernel declines: one through a link on a
mount with `nosymfollow`, one longer than the kernel takes, one with a
`.` behind a directory the caller may not search. A lookup that is read
for its success alone says that the kernel resolves the spelling to
some entry, and not that it resolves it to the directory in the
caller's hand: the walk's end can be the target of a link that the
kernel follows for nobody, a directory under the text of the working
directory that is not the kernel's working directory, or a directory
that lost its name between the walk and the lookup. So each directory
that a caller takes from a walk by a path is held against the kernel's
pin of that very spelling, ahead of the act in it:

- The preparation holds the nearest existing ancestor that way, and
  each level it takes by its path: one that ends in `.` or `..`, and
  one that stands where its creation is asked (`Trusted::taken`,
  `Trusted::made`).
- `make_state_dir` holds its parent that way, so a relative level is
  made below the kernel's working directory or not at all.
- The loader holds its file's parent that way at the moment it takes
  the hold, and names the file below the held parent. It asks the
  kernel of the whole path as well, with no link followed at its end,
  and that answer refuses alone: a path longer than the kernel takes,
  and a `.` behind a directory with no search, are refused as `Open`.
- The hosted start holds its directory that way.

A spelling that the kernel declines is refused with the lookup's error.
One that the kernel resolves to another place is refused with `ESTALE`,
the errno the walk itself answers for a `..` that reaches another
directory than the one it descended through. The loader refuses both as
`Open`, as the failed open of the whole path was. The kernel's answer
only turns away more. What a caller reads or makes comes from the
judged descriptor, and a path the walk refuses stays refused where the
kernel resolves it.

A preparation, a making and an admission close the same way (`stands`):
the walk of the whole path, the kernel's pin of it, a directory at each,
and one place for the two. Where the call made or took the last level,
that held level is the same place as well. The walk admits a private
regular file by its owner and mode, so its success alone does not say
that a directory stands. The close claims the directory no further: the
bind command hands the spelling on to the binder, which looks it up
anew under its lock, and nothing here holds the directory from the
preparation to the lock.

A level is made where the kernel would make it. A level spelled with a
`.` behind its name is taken by its path and made by nobody
(`made_name`). A level that stands where its creation is asked is taken
as a creation by the path takes it, whatever the creation answers:
where the kernel resolves the level's spelling to a directory, that
directory is walked, judged and held against the kernel's pin, and a
walk that fails there returns its own refusal, with the error of a step
that failed. Where the kernel resolves the spelling to no directory, as
for an entry of another kind, a link with no target and a link that the
kernel follows for nobody, the creation's error stands. A lookup that
fails is no such answer, by clause (2) of the entry of 2026-12-27 in
`docs/DECISIONS.md` that opens "The answered record write clears an
empty leftover" ("a failed read is no answer"): only an error by which
the kernel says that the spelling leads to no entry (`ENOENT`,
`ENOTDIR`, `ELOOP`, `ENAMETOOLONG`) leaves the creation's error, and
every other, that of a directory on the way that the caller may not
search (`EACCES`) among them, returns as a read of the level that
failed (`reaches_nothing`). A level that
stands is synced into the held directory above it as a made level is,
one sync a call, since a call that made it can have ended ahead of its
sync and the caller writes its first record in the level it is given.
Where the open or the sync of that directory fails, the call made
nothing, so the fault is no creation's: the call ends with the fault of
a read that failed, under the path of the directory above the level
with that error, and removes nothing.

The invariant: no other user can give a name on the way to the state
directory, or the name of a file the loaders read in it, to another
entry between the rule's judgment and the act that follows it; and the
directory a call acts in is one that the kernel resolves the call's own
spelling to when the call takes it.

Reason: a walk that judged behind the whole resolution opened entries
below one the rule refuses and named the deepest failing spelling, so a
path through `/proc/self/root` was refused under the link's name, and
two entries of one rule differed in what they refused. The loaders, the
preparation, `make_state_dir` and `admit_state_dir` judged by the walk
and then opened, made or read by the path, so a directory that took an
ancestor's name between the two received the act. Acting below the
walk's directory alone let in what the kernel's resolution of the
spelling had turned away, and so did a lookup read for its success
alone: a level was made in the target of a link that the kernel follows
for nobody, a relative level in another directory than the kernel's
working directory, and a file was loaded from one tree under a path
that named a refused file of another.

What changes for a caller:

- A path that fails the rule at several entries is refused by the
  first of them in the order of resolution, and a path whose walk
  cannot be completed is refused by an entry ahead of the failed step
  that fails the rule. The public entries give `Proc` where they gave
  the type `0x9fa0`, and `kestrike-bind` prints a cause and its remedy
  for it, as it did for that type.
- A preparation over a spelling that the kernel declines is refused
  with the lookup's error, as `StateDirFault::Unexamined` of the
  spelling it asked. Made by the path, the same preparation ended with
  the creation's own error: `EEXIST` for a link that stands at the end,
  and the `mkdir`'s lookup error for a missing level below a link. A
  level that the kernel's own creation finds standing as such a link
  still ends with the creation's `EEXIST`.
- A directory renamed away behind the hold keeps the act. A loader
  reads the judged directory's file, where it read what the directory
  that took the name held, and a preparation or a making puts its
  levels in the judged directory. Where the path leads elsewhere by
  then, the levels stand in the judged directory and the call is
  refused at its close, also where a directory stands there.
- A directory renamed away between the walk and the kernel's lookup
  gets no act: the call is refused with `ESTALE`, as
  `StateDirFault::Unexamined` of the spelling asked, and makes nothing;
  the loader refuses as `Open`. Made or opened by the path, the act
  went to the directory that took the name.
- A making or a preparation of a relative path whose walk starts in
  another directory than the kernel's working directory is refused the
  same way and makes nothing.
- `admit_state_dir` refuses where the entry its walk ended at is no
  directory, also where the path names a directory by then, and where
  the walk's end and the entry the kernel resolves the path to are two
  directories.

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
its two wordings of a refusal, behind the error of a step of the walk
that failed; it drops the walk's descriptor and makes a separate check
and open of the canonical path. The inspector's word (`record_reads` in
`crates/kestrike/src/bind/record_reads.rs`) and the lab provision
(`Provision::admitted` in `crates/kestrike/src/host/provision.rs`)
still open the state directory by its path behind the walk.

Not shown: no case runs on a mount with `nosymfollow`; two stand-ins of
the test build answer for the kernel as such a mount does, one for the
next lookup and one for the spellings a case names. A working directory
under a mount is held by two cases: one in every lane, where a stand-in
of the test build answers the text of the working directory, which
shows the rule and not the kernel; and one over a real mount, whose body
runs only where a user namespace may mount a tmpfs. The cases on a
renamed parent change the tree at two points the test build gives, at
the walk's end and behind the hold, and no case shows a second process
winning either window. On a host where `/proc` is no process file system
the refusal by the text `/proc` is reasoned from the check and held by
no case of its own. The case over a FUSE mount runs its body only where
a user namespace may mount one.

Limits:

- A relative path's working directory is walked by its text and not
  held. A caller that makes below the walk's end holds that end against
  the kernel's resolution of the relative spelling.
- For a path that ends in a link whose text names the directory that
  holds it, as `.` does, the entry judged last is the link, and the
  directory returned is the one that holds it, which the walk judged
  ahead of the link.
- `/proc` is told by type only where the descriptor's file system
  answers `fstatfs` as the process file system does.
- Where a sync of a made level fails and the removal of the level fails
  as well, the level stands with no sync of its name, and a later call
  takes it as standing.
- The hold is made at one moment. A directory that loses its name
  behind the hold keeps the act, and the preparation's close refuses
  the call where the path leads elsewhere by then. Nothing holds the
  directory past the close.

Rejected:

- The walk alone, with no word of the kernel. It reads a key file and
  makes a state directory through a link on a mount whose owner set
  `nosymfollow` to have no link followed.
- The kernel's lookup read for its success alone. It shows that the
  kernel resolves the spelling to some entry, and the call goes on in a
  directory that another walk reached.
- The kernel's resolution alone, by an open or a `mkdir` of the
  spelling behind the walk. It acts on whatever the spelling names by
  then.
- `openat2` with its resolve flags in the walk's place. The walk judges
  each entry between its open and the next step, which one call of the
  kernel's resolution does not give.
