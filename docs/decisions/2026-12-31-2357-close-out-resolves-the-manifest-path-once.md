# 2026-12-31. The FIS controller's close-out resolves the hardware manifest's path once, strictly, ahead of the judgment

A credited lane receipt is judged against the hardware manifest under one
name. `credit` of `crates/kestrike-tools/src/fis_controller/finish.rs`
resolves the path the invocation gives once, ahead of the judgment.

- The resolution is strict and bound to the file the kernel found. It is
  `bound` of `crates/kestrike-tools/src/fis_controller/bound.rs`, which
  the word `prefix` of the tool `native-install` calls as well. The
  kernel looks the path's pure spelling up, every name of it. The
  resolution follows only where that lookup finds an entry. The entry at
  the resolved path is then looked up and held to the entry the first
  lookup found: by device and inode for the manifest, and by the mount ID
  as well for PREFIX.
- A path with an absent name, a link that loops or a directory the user
  cannot search does not resolve, also where a `..` dropped with the name
  ahead of it would leave the name of a file that stands. Neither does a
  path whose resolution fails behind a good lookup, nor one whose resolved
  path names another entry than the lookup found.
- The resolution between the two lookups is `resolve` of the controller's
  `Seam`, whose default is `fs::canonicalize`; the production seam keeps
  the default.
- The judge reads the manifest at the resolved path.
- A credited section names the resolved path beside the digest the
  receipt holds, which the judge held to the bytes it read at that path.
- A path that does not resolve withholds the proof and raises no error
  of the finish. The judge is not asked. The refusal is the sentence of a
  receipt that cannot be judged against the manifest, with the path as
  given and the lookup's error, or the resolved path that differs. It
  goes to the section as every refusal of the finish does: it sets the
  inconclusive verdict and the first failure only where no failure
  stands, and a failure that stands keeps its place. The proof is
  withheld either way. The cleanup behind the finish goes on, its
  deletion of the template included.

Reason: the judge read the manifest at the path as given, and the
section then named a path resolved anew behind the judgment. A link on
the path that moved during the judgment left the section with the name
of one file beside the digest of another. One resolution ahead of the
judgment gives the judge and the section the same name.

The resolution starts with the kernel's lookup because the judge's open
of the given path was one. A resolution that takes a name whose lookup
fails as a plain name, and drops it at a `..`, credits a receipt against
`<d>/hw.json` where the invocation names `<d>/staging/../hw.json` and
`staging` is gone. `fs::canonicalize` alone is the C library's
`realpath`, which can back over a `..` with no search of the directory
ahead of it; the entry of 2026-12-15 on `prefix` of the tool
`native-install` in [Decisions](../DECISIONS.md) records that.

The resolved path is held to the lookup's entry because the two calls
answer apart: the resolution follows the text of each link, the kernel
follows a link of a procfs into another root, and a link can move
between the two calls. A resolved name taken unheld can be another file
than the one the lookup found. The word `prefix` held its resolved path
to its spelling by the same comparison, so the lookup, the resolution
and the comparison stand in one function that both callers use, each
with its own look. That function stands in the controller's library for
two reasons: `crates/kestrike-tools/src/paths.rs` is a path the chaos
contract freezes, and the scan of the controller's sources,
`the_controller_s_source_sends_only_describes_and_fis_calls` of
`crates/kestrike-tools/tests/fis_controller/call_sites.rs`, admits no
path of the tool `native-install`.

A path that does not resolve is no error of the finish because the
cleanup runs the finish ahead of its deletion of the template, and an
error of the finish ended the cleanup with a known template standing.

The cases stand in `crates/kestrike-tools/tests/fis_controller/finish.rs`:

- `a_manifest_link_moved_during_the_judgment_leaves_the_judged_file_s_path_beside_its_digest`
- `a_manifest_path_through_a_directory_that_is_gone_at_the_finish_gives_no_credit`
- `a_manifest_path_through_a_standing_directory_is_credited_under_its_resolved_path`
- `a_manifest_path_through_a_directory_the_user_cannot_search_gives_no_credit`
- `a_resolved_path_that_names_another_file_than_the_lookup_found_gives_no_credit`
- `a_manifest_link_that_loops_at_the_finish_of_an_interrupted_episode_leaves_the_cleanup_its_deletion`
- `a_resolution_that_fails_behind_a_lookup_that_found_the_manifest_leaves_the_cleanup_its_deletion`

What this does not give: the judge opens the resolved path by name, with
its type check and its open as separate steps. A file put at that name
behind the second lookup is the one the judge reads and the section
names.

NOT KEPT, for a manifest path that is a link which stands unmoved through
the judgment: that the judge is handed the link as the invocation spelled
it. The judge is handed the resolved path and reads the manifest there,
and a judgment that gives no verdict is recorded with the path as given.
The case
`the_judge_is_asked_under_the_manifest_s_resolved_path_and_the_section_names_it`
holds the resolved path and refuses the link, where the case ahead of this
decision held the link and refused the resolved path; the two forms
exclude each other, so no case holds both.

It replaces one clause of the entry of 2026-12-15 that opens "`prefix` of
the tool `native-install` looks PREFIX up as spelled, with one
`fs::metadata`": the lookup ahead of the resolution is one `statx` of the
spelling, which `bound` makes through the word's look, and the
comparison takes the identity that lookup found, where the word looked
the spelling up once more behind the resolution. Each refusal of the
word, its sentence and its order stand.
