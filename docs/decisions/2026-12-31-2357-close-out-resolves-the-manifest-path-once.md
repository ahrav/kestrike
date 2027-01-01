# 2026-12-31. The FIS controller's close-out resolves the hardware manifest's path once, strictly, ahead of the judgment

A credited lane receipt is judged against the hardware manifest under one
name. `credit` of `crates/kestrike-tools/src/fis_controller/finish.rs`
resolves the path the invocation gives once, ahead of the judgment.

- The resolution is strict. The kernel looks up the path's pure spelling
  with one `fs::metadata`, which looks every name of it up, and
  `fs::canonicalize` gives the resolved path only where that lookup finds
  a file. A path with an absent name, a link that loops or a directory
  the user cannot search does not resolve, also where a `..` dropped with
  the name ahead of it would leave the name of a file that stands.
- The judge reads the manifest at the resolved path.
- A credited section names the resolved path beside the digest the
  receipt holds, which the judge held to the bytes it read at that path.
- A path that does not resolve withholds the proof and raises no error
  of the finish. The judge is not asked. The section records, as an
  inconclusive failure, that the receipt cannot be judged against the
  manifest, with the path as given and the lookup's error: the sentence
  of a judgment that gives no verdict. The cleanup behind the finish
  goes on, its deletion of the template included.

Reason: the judge read the manifest at the path as given, and the
section then named a path resolved anew behind the judgment. A link on
the path that moved during the judgment left the section with the name
of one file beside the digest of another. One resolution ahead of the
judgment gives the judge and the section the same name.

The resolution is the kernel's lookup because the judge's open of the
given path was one. A resolution that takes a name whose lookup fails as
a plain name, and drops it at a `..`, credits a receipt against
`<d>/hw.json` where the invocation names `<d>/staging/../hw.json` and
`staging` is gone. `fs::canonicalize` alone is the C library's
`realpath`, which can back over a `..` with no search of the directory
ahead of it; the entry of 2026-12-15 on `prefix` of the tool
`native-install` in [Decisions](../DECISIONS.md) records that and takes
the same lookup ahead of the same call.

A path that does not resolve is no error of the finish because the
cleanup runs the finish ahead of its deletion of the template, and an
error of the finish ended the cleanup with a known template standing.

The cases stand in `crates/kestrike-tools/tests/fis_controller/finish.rs`:

- `a_manifest_link_moved_during_the_judgment_leaves_the_judged_file_s_path_beside_its_digest`
- `a_manifest_path_through_a_directory_that_is_gone_at_the_finish_gives_no_credit`
- `a_manifest_path_through_a_standing_directory_is_credited_under_its_resolved_path`
- `a_manifest_path_through_a_directory_the_user_cannot_search_gives_no_credit`
- `a_manifest_link_that_loops_at_the_finish_of_an_interrupted_episode_leaves_the_cleanup_its_deletion`

What this does not give: the judge opens the resolved path by name, with
its type check and its open as separate steps. A file put at that name
behind the resolution is the one the judge reads and the section names.

It replaces no other decision.
