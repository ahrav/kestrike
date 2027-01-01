# 2027-01-01. A whole record and a seed of the watermark log hold the file they publish to the log's name and to its table's length, and a reload looks at the log's name ahead of the published file's owner, mode and links (`FileLog::record`, `FileLog::seed` and `FileLog::finished` in `crates/kestrike/src/storage/store/watermark.rs`).

The ruling on the two looks, on their order and on the kinds was made in
place of the repository's owner. This entry adds to
[the entry of 2026-12-30](2026-12-30-1246-watermark-log-exact-length.md)
on the one function that holds the log's file to an exact length. It
closes the limit which that entry states for a whole record and a seed.
Each refusal of that entry stands.

A record and a seed. Behind the publication and behind `written`'s look
at the new file's owner, mode and links, and ahead of keeping the file
and its table, each of the two looks at the file as a reload's last look
does (`Table::stands`): the log's name first, then the file's length
against the table that the call wrote, by `exact` with the cause of a
look behind a sync, `Resized::Behind`. No second length function and no
new cause stands beside them.

What a caller sees. At these looks, a log's name that links another file
than the published one returns kind `NotFound` with the text
`entity not found`. A name that links nothing returns the lookup's own
error, kind `NotFound` with the text
`No such file or directory (os error 2)`. A change of the name that the
atomic writer meets itself behind its rename keeps that writer's own
text. Where the name stands and the published file has another length
than its table's, the call returns kind `InvalidData` that carries
`Resized::Behind`, whose text opens with `invalid data` and reads
`invalid data: the watermark file has another length than its table
behind the sync`. Neither refusal undoes the publication. Behind each
the log keeps no open file and no table, so its next raise replaces the
file whole. Behind a refused record the store client stays withdrawn, as
behind every record that fails: its alarm is `Log` where none stood
before the record, and a run of the zone reconciler prints
`the watermark did not record: <error>` with that text and exits 3. A
refused seed is a failure of `init`, which prints
`state directory <path>: <error>` and exits 4.

A reload. In both of its arms, the copy of a format 3 file and the
conversion of a format 2 file, the look at the log's name (`named`)
stands ahead of the look at the published file's owner, mode and links
(`owned`). A published file that lost the log's name answers `NotFound`
whatever its link count reads; it answered `PermissionDenied` where it
kept two other names. A published file that the log's name links and
that has a second name answers `PermissionDenied`, as before. The last
look, at the name and then at the table's length, stays, and the reload
samples the published file's length once, as before. In the converting
arm `unconverted` stands on the writer's call and on no look behind it,
so the `NotFound` of a look at the name and the `InvalidData` of the
look at the length leave with their own kind.

Reason: a whole record or a seed that returned `Ok` over a file which
another writer lengthened, cut or renamed aside inside the call reported
a log that no load of the path reads as the call wrote it. Behind such a
record the client went on serving. The next in-place raise refused the
file, and the next start read whatever the name then held. The kind
`NotFound` states a lost name: a reload that answered a second link for
a published file with no entry at the log's name named another state
than the one the path was in.

The invariant: every admitted client's watermark is one the log holds.

What stays. No format of the log changes. An in-place raise gets no new
look, and its order ahead of the write stays the name, the second link,
the length. A record and a seed keep `written`'s look at the owner, the
mode and the links ahead of their look at the name.

The cases stand in
`crates/kestrike/src/storage/store/watermark_tests.rs` and in
`watermark_formats_tests.rs` beside it.
`a_file_lengthened_inside_a_whole_record_or_a_seed_refuses_the_call_and_a_load`
is the case that the entry of 2026-12-30 cites under its former name as
the pin of its limit, turned: it rejects a record or a seed that returns
`Ok` over a file one slot longer than its table.
`a_rename_over_the_path_refuses_the_record_it_falls_inside_and_the_raise_in_place_behind_it`
rejects a record that returns `Ok` where the path names another file,
also where the record's file keeps a name of its own and its length.
`a_reload_answers_not_found_for_a_published_file_that_lost_the_log_s_name_and_keeps_two_others`
rejects a reload of either format that answers `PermissionDenied` there.
Over the code as it stood each of the three fails, one run on an aarch64
host.

Limits: a look at a name is a sample and no exclusion. A change of the
name or of the length behind the look passes it, and the next look or
the next load judges the file as that change leaves it. A record and a
seed answer `PermissionDenied` for a new file that lost the log's name
and that `written`'s look refuses, as one with two other names is, where
a reload whose look at the name meets the loss answers `NotFound`. The
cases run over a local file system. The log's model,
`quint/marklog.qnt`, holds no length, as the entry of 2026-12-30
records, and no look at a name. Both discrepancies are left.
