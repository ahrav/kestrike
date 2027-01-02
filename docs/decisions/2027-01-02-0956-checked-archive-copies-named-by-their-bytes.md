# 2027-01-02. The link name of each checked copy of an archive of the `spdk-sys` link plan carries the SHA-256 of the copy's bytes

`crates/spdk-sys/build.rs` names its copy of each archive of the link plan
`spdk_sys_checked_<archive>_<digest>`, where the digest is the SHA-256 of the
copy's bytes in hexadecimal digits, and the copy's file `lib<that name>.a`.
`copy_name` of `crates/spdk-sys/native/metadata.rs` is the one rule for both
kinds of copy. A system library's copy keeps the name it had,
`spdk_sys_bare_<name>_<digest>`. The two prefixes differ, and the digest is
the end of a name, so no archive's name turns a name of one kind into a name
of the other.

The script takes the digest from the staged copy. It makes the copy under
`lib<archive>.a.created` in the staging directory, holds it to the magic of an
archive that holds its members, reads it once for its SHA-256 and renames it
there to the name that carries the digest. Every later check reads the file
under that name, the link line names it, and publishing renames the
directory. So the file that the checks read, the file that the link line
names and the file in the published directory are one file under one name.

## The promise that comes back

The entry of 2026-12-15 in [Decisions](../DECISIONS.md) that opens "The
`spdk-sys` build script links copies of the install's archives that it makes
and checks in the same run" held this sentence until 2026-12-24:

> Each link line names a copy by its link name, so every link of a crate that
> depends on `spdk-sys` reads the archive bytes the script's last run checked,
> also where an earlier search path of the link holds an archive under the
> install's name, and a run that refuses an archive leaves the copies and the
> `link-plan.txt` of the last run that passed.

The change of 2026-12-24 set "and but for the limit that follows" into it and
added the limit: "a link line names a library and not a file, so a directory
ahead of the script's that holds a file under a copy's link name supplies that
file. A plan's archive's link name is one name in every build of this crate."
Under that one name a second build's copies' directory, ahead of this build's
in a link's search order, supplied the second build's copy, whose bytes this
build's script never checked.

With this decision the sentence is kept again without "but for the limit that
follows", for every file that a run of the build script made. Every link of a
crate that depends on `spdk-sys` reads the archive bytes that the script's
last passing run checked, also where a directory ahead of the script's in the
link's search order holds another build's copies, or the link fails. A link
line names the digest of the checked bytes. Another build's copy of other
bytes stands under another name and supplies nothing. Another build's copy
under the same name holds the same bytes.

NOT KEPT: a file that somebody puts by hand, in a directory ahead of the
script's, under a copy's link name whose digest is that of other bytes is not
checked, and the link takes it. The script gives Cargo names and directories.
It does not order the search paths of a dependent crate's link, and no run of
the script makes such a file. This holds for both kinds of copy, as the
standing entry says of a system library's copy.

Two ways for the build to shut that file out were read and not built, because
neither holds for every crate that depends on this one:

- A link argument that names the copy by its path, `cargo::rustc-link-arg`.
  Cargo hands a build script's link arguments to the targets of the script's
  own package alone. A dependent crate's link gets none of them and still
  takes the library by its name.
- Each copy bundled into this crate's library file, so that a dependent
  crate's link reads the library file and searches for no copy. The compiler
  finds the file to bundle by the same search, over the search paths of this
  crate's own compile, and a directory that the Rust flags name ahead of the
  script's supplies the hand-put file there for every dependent crate at
  once. It would also be a second mechanism beside the copies' directory.

## What follows from the name

- `link-plan.txt` holds the copy's link name ahead of the installed path on
  each line of a plan's archive: `archive <link name> <installed path>` and
  `static <link name> <installed path>`. The lines `copy <link name>` and
  `system <library>` stand as they were. The registry probes of
  `crates/spdk-sys/src/registry_tests.rs` link each copy by the name that its
  line holds and make no name from a path.
- The campaign supervisor's record of a build
  (`crates/campaign-supervisor/src/archive/build.rs`) holds the SHA-256 of the
  whole plan and reads no line of it. That digest now moves with the bytes of
  each archive of the plan.
- A run that finds the same bytes gives the same names and the same link
  lines. A run that finds an archive changed gives its copy another name, and
  no copy stays under the older name behind a run that passed: publishing
  clears the copies' directory whole. A run that refuses an archive leaves the
  copies and the plan of the last run that passed, as before.
- A library that the metadata names by its archive's path and bare as well
  still gives no digest. The script reads that from the plan's own list of
  copies. Before, it looked up the file name of the plan's copy, which no
  longer stands without a digest.

Reason: a linker takes a library by its name and not by its path, so only the
name can tell one build's copy from another's. The owner ruled on 2027-01-02
that no promise of the product is loosened during a run and that the strongest
version that can be kept stands.

What it costs: the script reads each staged copy of a plan's archive once
more, for its digest, at each of its runs.

## The cases

In `crates/spdk-sys/src/select_tests.rs`:

- `a_second_build_s_copy_of_a_plan_s_archive_in_a_directory_ahead_supplies_nothing_to_the_link`:
  two builds of two installs whose archives differ under one pair of names,
  and a link under the first build's lines with the second build's copies'
  directory ahead.
- `an_archive_of_changed_bytes_links_under_another_name_and_no_copy_stays_under_the_older_one`.
- `a_rerun_over_the_same_bytes_gives_the_same_names_and_a_build_with_no_change_links_nothing`.
- `a_library_named_by_its_path_and_bare_whose_archive_is_refused_fails_the_build_at_the_archive`:
  a refusal that stood before and stands. The script reads from its list of
  copies whether the plan holds a library, and a library whose archive it
  refuses ends the build there and is not taken for one that the plan lacks.

`the_probe_links_each_copy_by_the_name_that_the_plan_holds` of
`registry_tests.rs` holds the probe to the plan's names, and
`a_copy_s_link_name_is_its_kind_s_prefix_its_library_and_the_sha256_of_its_bytes`
of `metadata_tests.rs` holds the rule. The cases read each name by `sha256sum`
and by its written prefix, not through `copy_name`. The five cases that the
entry of 2026-12-15 names stand and pass.

## What this replaces, and what stands

This replaces three parts of the entry of 2026-12-15: the words "and but for
the limit that follows", the limit's second sentence, "A plan's archive's link
name is one name in every build of this crate.", and the words "under the link
name `spdk_sys_checked_<archive>`". The limit's first sentence stands as a
fact about a link: a file under a copy's link name in a directory ahead of the
script's supplies that file. What such a file can be has changed. Another
build's copy under that name holds the same bytes, for a plan's archive as for
a system library, and only a file put there by hand does not.

It adds to the entry's sentence on `link-plan.txt`, which keeps the libdir's
paths: each line of a plan's archive now holds the copy's link name as well.
The rest of the entry stands, its last limit among them: a copy changed inside
the target directory under its unchanged modification time reruns no check. No
byte of that entry changes.

Not shown: a death of the script inside its publishing, between the rename of
the copies' directory and the write of the plan, is reasoned and not run. The
copies then stand under the names of their own bytes beside the older plan,
and Cargo runs the script again before a link of this crate.
