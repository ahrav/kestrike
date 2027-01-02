# 2027-01-02. A whole write of the watermark log looks at its name behind the directory's sync, and a log that lost its name there replaces nothing until a reload or a seed succeeds

This file replaces one clause of the entry of 2026-12-22 in
[Decisions](../DECISIONS.md) that opens "A file that the soak store or a
watermark log opens by name stands on the mount of the directory that holds
it", in that entry's limits. Where this file and that entry differ, this file
holds. The functions named here stand in
`crates/kestrike/src/storage/store/watermark.rs`.

**The clause it replaces.** The entry's limits say that "`FileLog::record`,
the converting reload's record and the store's create write a new file through
the record writer, which makes it in the held directory and renames it, and
compare no mount". For the log that is so no longer. Behind the writer's
return, which is behind its directory sync, `FileLog::record`, `FileLog::seed`
and both forms of `FileLog::reload` hold the file they wrote against the log's
name at one look, `FileLog::kept`. The look pins the entry at the name,
compares its mount with the directory's (`HeldDirectory::placed`), compares the
pinned entry with the written file by device and inode, reads that file's
count of links (`HeldDirectory::link_placed`), and then takes one sample of
that file's metadata for its length and, once more, its count of links. The
store's create is as the entry says.

**What a caller sees.**

- `NotFound` where the name links another file than the one written, or
  nothing, and where the written file has no link left at the sample behind
  the look. The path holds that other file or names nothing, and a load of the
  path reads none of this write. A record that returned `Ok` there before,
  over marks that no load reads, now refuses.
- `InvalidData` that carries `Misplaced` where a mount covers the entry at the
  name, or where the entry's mount was not read. A read of the mount that
  fails for a cause that passes, as where the kernel turns it down for memory,
  refuses a write whose file stands at the name, whole and synced. For a seed
  this means that `State::init` of `crates/kestrike-reconciler/src/state.rs`
  can return that error with the empty watermark in place; a second `init`
  then answers `Initialized`, and the open that follows loads the file.
- `InvalidData` with no cause where the name links the written file and the
  file's length is not its table's, a header and its slots. A whole write
  makes one read of the written file's metadata more for it.
- The lost-name state. Behind a `NotFound` of that look, every later `raise`
  of that log, one that brings no durable mark included, and every later
  `record` answers `NotFound` and writes nothing. A `reload` or a `seed` that
  succeeds leaves the state, and so does a new log over the path, as each
  start makes one. A `reload` or a `seed` that fails leaves the log in it.
- The store client withdraws under the log alarm on each of these refusals,
  as on every failed log write.

Reason: every admitted client's watermark is one the log holds (WATERMARK in
`storage/store/client.rs`). A record and a seed kept the file the writer
returned with no look at the path behind it, so where another writer renamed a
file over the name, removed it or moved the written file aside, behind the
writer's own look and ahead of the directory's sync, the write returned `Ok`
over marks that no load of the name reads, and the client cleared its alarm.
The state stands because a whole record renames over whatever the name links.
A log that had returned `Ok` there kept its file open, so its next raise wrote
in place, found the name with another file and refused with that file whole.
A log that refuses at the record and then forgets what it saw would record
whole at the next raise and rename over the other writer's file, whose marks
can stand above its own. A raise with no durable mark is refused in the state
as well: the marks the log last wrote stand in a file that the log's name
does not link, so an `Ok` would let an answer go out that the log of the next
start does not cover.

**What this does not give.**

- The look answers for the name at its read alone, and it is enough under one
  premise: one logical writer changes the file's contents and the names of the
  log's directory, the name links the written file from the start of the
  write's directory sync through the look, and the next start resolves the
  same directory. Outside that premise no look at a path is enough. A name
  that changes behind the look, a name taken and given back ahead of the
  directory's sync or while it runs, bytes of the file's own length laid over
  it in place, and a file moved aside behind the look's pin of the name all
  pass.
- Behind such a refusal, and behind a failure that returns ahead of the look,
  as a directory sync that failed, the name can hold a third file, neither the
  previous record nor the new one, or none. A file another writer put there
  can load, with marks below those the client acknowledged, and the next
  start's client then checks its results against that file's marks. A log
  that loads is no proof of repair. `WatermarkLog::record` and the part "A host
  owner's failed watermark log" of
  `docs/runbooks/failover/RB-store-degraded.md` say so.
- Two other refusals for a lost name set no state: the in-place raise's own
  looks at the name, ahead of its write and behind its sync, and the record
  writer's own look behind its rename. The call behind either records whole
  and renames over what the name links, as before this decision.

The cases, in `storage/store/watermark_tests.rs` and
`storage/store_lost_name_tests.rs`:
`a_record_and_a_seed_refuse_a_file_that_lost_the_log_s_name_ahead_of_the_directory_s_sync_and_keep_no_open_file`,
`a_log_that_lost_its_name_refuses_each_raise_and_record_until_a_reload_or_a_seed_that_succeeds`,
`a_rename_over_the_path_during_the_record_keeps_the_raise_out_of_the_other_file`
and
`a_whole_record_whose_file_lost_the_log_s_name_fails_the_reads_it_raised_for_and_withdraws_the_client`.
