# 2026-12-29. The measurement frame takes a campaign's `revision.commit` and `baseline.commit` only where Git resolves each to itself as a commit, and it reads Git's answer and not its failure

This file rewrites no word of an older entry. It names two entries under
"Judges and receipts" in [Decisions](../DECISIONS.md), of 2026-12-13 on the
pinned readers and of 2026-12-28 on the registered target. It changes two
rules of a receipt: what a campaign under an earlier policy pin needs to read
`retained`, and what a revision contrast needs for a decided ticket. Each now
also needs the campaign's `revision.commit` and its `baseline.commit` to be a
commit's own id in the clone that reports, as "The rank" and "Who needs both
commits" state.
Paths are under `crates/kestrike-tools/src/measurement_frame/` unless one is
written whole.

**What the frame asks of a commit's id.** A campaign is credited with a
record, reads `retained`, takes a decided ticket and names one build as both
arms only where its `revision.commit` and its `baseline.commit` each resolve to
themselves as a commit in the checkout that reports: Git's one lookup of
`<id>^{commit}` exits 0 and prints the id itself. `held_show` of
`repository.rs` holds the revision to that ahead of each blob it reads there,
and `report` asks `own_commit` once for the baseline of every campaign that
names a policy and a baseline, whatever reasons the registration gave.

**Reason.** `is_revision` of `campaign.rs` admits both ids by their spelling,
forty lowercase hexadecimal digits, which every SHA-1 object id has, and Git
peels the id of an annotated tag that ends at a commit to that commit, through
a tag of a tag as well. The read at a campaign's commit took the lookup's exit
alone, and the frame made no read at the baseline. A campaign that named such
a tag's id was therefore credited with the three records of that commit, with
the policy record of a retained campaign and with the target that commit
registers, while its campaign id, its cell keys and its comparison carried the
tag's id; and a revision contrast whose two arms were one commit under two
ids, with equal patch digests, drew no reason for one build run as both arms,
so its blocks could decide. A receipt is evidence about the commit it names,
and two arms that are one commit under two ids show no revision effect. The
fault was read from the source; no campaign is known to have named a tag's id.

**The words.** An id that Git resolves to another commit gives
`revision '<id>' is the id of no commit: it resolves to commit <commit>`. An
id that Git resolves to no commit, the id of a tree, of a blob, of a tag that
ends at one or of no object of the clone, gives the sentence that stood,
`revision '<id>' names no commit of this repository`. Both are refusals, and
each reader adds what the refusal leaves open: at the revision
`, so nothing shows the records preceded the runs` and, for a campaign above
version 6 that names a target, `, so the registered target is unestablished`;
at the baseline `, so the campaign's baseline is unestablished`.

**The rank.** The reasons stand in one list, in the order of the registration,
the baseline, the campaign id, the registered target and the held policy
version; the campaign id is derived from both commits, so what it rests on
stands ahead of it. Under another policy pin than the records' each reason of
that list withholds `retained`, so a campaign under an earlier policy whose
revision or baseline is such an id reads `inconclusive`. Under the records'
policy each of the first four leaves a revision contrast's ticket undecided,
demotes the hit gate's result and binds no gate sample: the bound verdict
reads `INCONCLUSIVE`, while the comparison's bounds and member verdicts are
still computed from the two arms as the campaign writes them. Two equal
written arms name one build only where their id is a commit's own, and draw
the id's reasons where it is not.

**Who needs both commits.** A revision contrast whose baseline's commit the
clone lacks, as a shallow clone of the candidate does, draws the standing
sentence with the baseline's tail, where nothing read the baseline before. So
`report`, `ticket` and `acceptance judge`, and `readiness judge` where its
inputs name a comparison campaign, need both commits in their clone. A record
of an earlier pin can so lose `retained` for want of its baseline in the
reporting clone: its receipt reads `inconclusive` there, and `retained` in a
clone that holds both commits. Each baseline costs one more start of Git.

**The read.** For the report and for `check --base` alike, the frame reads
Git's answer and not its failure, and it reads the path of the commit it first
resolved.

- A lookup of a commit that ends with exit 0 is an answer, and one that ends
  with exit 1 the negative answer. Any other end, a signal among them, is a
  fault that carries Git's status and its standard error, so a failing Git
  writes no `names no commit` into a receipt.
- An error that Git reports beside exit 0 or exit 1, a line of its standard
  error that opens with `error:` or `fatal:` under `LC_ALL=C`, is the same
  fault at a lookup, at the listing and at each `cat-file` start. Git ends the
  lookup of a commit object whose bytes are another's with exit 1 and
  `error: hash mismatch <id>`. One line beside exit
  1 stays the negative answer:
  `error: <lookup>: expected commit type, but the object dereferences to <kind> type`
  for the lookup that Git was given, which Git writes for a readable tree or
  blob. Git writes at most 4,095 bytes of that line, so a lookup with which
  the line is longer is held to the line's first 4,095 bytes. A line that ends
  inside the lookup shows neither the kind nor the words behind the lookup;
  it is Git's line for the lookup all the same, and the name is turned down.
  A name whose inner expression Git reports so, as `<a tag of a tree>^0`,
  ends as the fault.
- The path's entry is listed in the tree of the commit that the first lookup
  printed, with `ls-tree -z --full-tree <commit> -- :(literal)<path>`, in an
  environment without Git's four pathspec mode variables. An empty listing at
  exit 0 is the absent path and every other end of the listing is a fault,
  since Git lists nothing, at exit 1, below a tree it cannot read. So neither
  a branch or a tag that moves between the starts of Git nor a store with an
  unreadable tree changes or skips the comparison of `check --base`.
- The listing is held to one record of a mode and a kind that Git prints as a
  pair, a full object id of the width of the first id Git printed for the
  read, and the path, ahead of any `cat-file`; an entry of another kind than a
  blob is refused from the listing. A path of which a component is empty, `.`
  or `..` is a fault ahead of the listing,
  `'<path>' at <revision> is no path of a tree's entry: a component of it is empty, '.' or '..'`,
  by the rule `canonical` of the no-Python tool's tree reader, which is public
  for it: Git folds such a spelling and lists the entry under its own. No
  caller in the tree spells a path so.
- Each `cat-file` start is held to Git's exit ahead of its print and of the
  next start: exit 1 keeps the entry's refusal and any other end is a fault. A
  negative size is a fault ahead of the read of the bytes, and the bytes are
  held to the id of the entry, under SHA-256 for an id of 64 digits and SHA-1
  for one of 40, as well as to the size.
- A fault, and the refusal of a failed listing of the tracked files, quotes at
  most 1,024 bytes of a reply or of Git's standard error and, behind a cut,
  `[<count> more bytes]`. What decides the fault still reads the whole reply:
  this bounds the copy in the fault and not Git's output as it is collected.
  The refusal of a listing beside which Git reported an error at exit 0
  quotes that line under the same bound.
- A reply to a commit's lookup that is no full object id, as Git gives for an
  id behind a `^`, is refused as naming no commit.

**A base of `check --base`.** On a Git that answers and reports no error, over
a store it can read and for a name that does not move, `check --base` reads a
base that is a commit's id, a branch, a tag, a tag's id or `HEAD` as before,
and refusals name the base as the caller wrote it. A name with no colon, a
campaign's id among them, keeps its one lookup, of `<name>^{commit}`. Behind a
colon Git reads `^{commit}` as part of a path's name, so that lookup of
`HEAD:notes^{commit}` printed the id of a blob where the commit holds a file
`notes^{commit}`, the frame took it for the commit, found no log at it, and
`check --base HEAD:notes` skipped its comparison. For a name that holds a
colon the id Git printed, held to a full object id, is therefore looked up
once more as a commit, and such a base is refused as naming no commit, with
exit 2. A name with a colon that Git resolves to a commit with the peel behind
it, as `HEAD@{<a date with a time>}`, is read as before behind one more start.
A name that Git resolves to a commit only without the peel stays refused, as
it was: `<revision>:<path>` and `:<path>` at a submodule's entry, which end at
the first lookup, and a base that opens with `:/`, Git's search of every ref
for a commit by its message, which the frame turns down by its name, with no
start of Git. A name of a path is turned down whatever stands at the path:
where both lookups print a commit, a name with a colon outside every brace
names no commit. Git reads such a name as a path in a tree or in the index,
and an entry `<path>^{commit}` that is a link to a commit of the store gave
both lookups that commit, so `check --base HEAD:notes` compared with that
commit's log. The frame's scan opens a brace at `@{` and at `^{`, closes one
at `}` and takes the first colon outside every brace as the one that parts a
path's name. A colon inside a brace, as in a reflog date with a time and in
`^{/<text>}`, stays admitted. The scan is narrower than Git's own reading and
than what was read before: Git takes a date or a searched text to the last `}`
of the name, so a name whose date or searched text holds a `}` ahead of a
colon, as `HEAD^{/a}b: c}`, is a search of messages to Git and is turned down
here with the paths. The id that Git prints at the second start is
held to the width of the first, and one of another width is the fault
`revision '<revision>' resolves to an id of another width than the id Git first printed for it: '<id>'`.
The lookup of the base's name starts under the caller's locale, each locale
variable as the caller set it, as it did before this change: under a UTF-8
locale the two dots of `^{/x..y}` span two characters and not the two bytes
of one letter, so the base that Git finds for the caller is the base that
`check --base` reads. The words of Git that a fault of that lookup quotes
then stand in the caller's language.

**The Git children.** Each Git child of the frame, the listing of the tracked
files among them, starts

- without the variables of `REPOSITORY_VARIABLES` of
  `crates/kestrike-tools/src/git.rs` (`GIT_DIR`, `GIT_WORK_TREE`,
  `GIT_INDEX_FILE`, `GIT_COMMON_DIR` and `GIT_OBJECT_DIRECTORY`), as the
  pinned readers of the entry of 2026-12-13 do. Under an inherited `GIT_DIR`
  a read answered from the repository the variable names, in either
  direction: a commit the checkout lacks could pass and one it holds could
  read as absent;
- without `GIT_ALTERNATE_OBJECT_DIRECTORIES`, the constant `ALTERNATES` of
  `crates/kestrike-tools/src/tools/record_places/top.rs`, so a commit that
  only an object store of that variable holds reads as any commit the
  checkout lacks;
- with `-c core.useReplaceRefs=false`, the pair `STORED` of
  `crates/kestrike-tools/src/tools/no_python/tree.rs`, beside
  `--no-replace-objects` and `GIT_NO_REPLACE_OBJECTS=1`, so a repository's own
  `core.useReplaceRefs=true` brings no replace object back on a Git before
  2.42, from which on the flag holds the read whatever the configuration sets;
- without each variable whose name opens with `GIT_TRACE`, and with
  `GIT_TRACE2`, `GIT_TRACE2_EVENT` and `GIT_TRACE2_PERF` set to `0`, the value
  that outranks a target of Git's configuration, so a trace that the caller
  set puts no line on the standard error the frame reads;
- with the directory above the resolved top ahead of the entries of
  `GIT_CEILING_DIRECTORIES`, through `bounded` of
  `crates/kestrike-tools/src/kani/top.rs`, so Git's search for a repository
  ends at the top. A top with no Git directory of its own, below another
  repository's checkout, read that repository's commits and listed its index;
  it is now a fault of a read and a refusal of the listing, each with Git's
  own words, while a linked worktree reads as before. A top whose resolved
  parent's path holds a colon cannot be bounded, since Git's variable
  separates its entries by a colon: the frame refuses it ahead of any start
  of Git with
  `<parent> holds a colon, so GIT_CEILING_DIRECTORIES cannot end Git's search at <top>`,
  as the fault of a read and, behind `the tracked files cannot be listed: `,
  as the listing's refusal;
- with `LC_ALL=C`, under which Git writes the words `error:` and `fatal:` in
  English, at each start whose words the frame reads but one: the lookup of a
  campaign's commit, the second lookup of an id that Git printed, the listing
  of a path's entry, the three `cat-file` starts and the listing of the
  tracked files. The one is the lookup of the name that `check --base` was
  given, which starts under the caller's locale: where Git writes its words
  there in another language than English, that lookup is read by its exit
  alone.

The lister child keeps its environment, and the Cargo child keeps it with
`CARGO_ENCODED_RUSTFLAGS` set empty, as before.

**The judge's own reads.** `readiness judge` reads the checkout's commit, the
list of its changed files and the listing of its stored bytes with Git
children of its own, in the caller's environment
(`crates/kestrike-tools/src/readiness/checkout.rs`). Under a `GIT_DIR` and a
`GIT_WORK_TREE` that named a clean second checkout those three answered from
that checkout while the frame read the top, so a judgment passed its look at
the commit and at the changed files for one tree and read another. `judge`
now refuses, ahead of every read, an environment that holds `GIT_DIR`,
`GIT_WORK_TREE`, `GIT_INDEX_FILE`, `GIT_COMMON_DIR`, `GIT_OBJECT_DIRECTORY` or
`GIT_ALTERNATE_OBJECT_DIRECTORIES`, with
`the environment holds <names>, which can point Git at another repository, work tree, index or object store than this checkout's: judge runs without them`
and exit 2 (`refuse_redirected` of
`crates/kestrike-tools/src/readiness/command.rs`). It hands its reads no
environment of the frame's: under the frame's, a call whose `GIT_DIR` names a
checkout at another commit, which was refused, would pass. No Git hook of this
tree and no program that one starts runs `readiness judge`; Git can set
`GIT_DIR` for a hook, and a `judge` started below one is then refused.

**The listing of the tracked files.** A listing behind which Git exits 0 and
wrote, on its standard error, a line that opens with `error:` or `fatal:` is
refused with
`the tracked files cannot be listed: git ls-files exited 0: <that line>`,
with at most 1,024 bytes of the line and the count of the bytes left out, and
is not kept for the run, where it was grouped and cached whatever Git
reported: Git can leave a directory it cannot read out of a listing and still
exit 0. The rule for such a line is the one the no-Python tool holds its own
Git reads to, `reported` of that tool's tree reader, which is public for it; a
line of another kind, as a warning, passes.

**The policy record's second read.** Under another policy pin than the
records', the report's second read of the policy record is hashed against the
campaign's policy pin ahead of its parse, and a difference is the refusal
`commit <commit> does not hold policy version <version> at the report's second read of its record: its SHA-256 is <found>, not the campaign's <pin>`,
with no receipt: the registration hashes its own read of each record and
keeps no bytes, so `retained` could rest on bytes the campaign never pinned.

**What does not change.** The derivation of a campaign id; the shape a
campaign file admits; every other reason and refusal; the members of a
receipt; the four records below `verification/measurement/`; and the hit gate,
which names its candidate by the commit. `judge_sha256` moves with the judge's
sources, so `ticket` takes a receipt once the new build has written it again.
A sizing inputs file that names the rewritten receipt by its path and SHA-256
is cured of the old digest, and of no other ground on which the worksheet's
reader turns a receipt down.

**Limits.** The frame takes no answer from a reply beside which Git reports an
error. Of a reply it compares three things: the count of a blob's bytes with
the size Git gave, the bytes with the id of the entry, and a path's listing
with one record of that path. It verifies the
object store and the index no further than the Git commands it starts do, so a
store or an index written off Git's form that Git reads without a word is
outside what the frame claims.

Nothing here shows that every read of one judgment is of one checkout. Each
of these is as it was before this change, and none is turned away:

- a repository of its own at `scripts` below the top: `readiness judge` reads
  the checkout's commit with `git -C <top>/scripts rev-parse HEAD`, so that
  repository answers for the commit, while the repository at the top answers
  for the changed files, for the stored bytes and for the frame;
- `core.worktree` and other configuration, of the repository, of the user and
  of the caller's environment: with `core.worktree` in the repository's own
  configuration, Git's `status --porcelain` at the top reads clean while a
  tracked file at the top differs;
- the later listing behind a receipt's credit: the tool `verify-receipts`,
  which the acceptance judge starts to credit a lane's receipt, and a checker
  that it starts list the tree with Git again, under settings of their own;
- what the Git directory at the top, its index, its common directory and its
  `objects/info/alternates` point at;
- a fetch from a promisor remote for an object that a partial clone lacks,
  which was not tried;
- a graft file, `info/grafts` of the Git directory: with one that states no
  parent for `HEAD`, Git ends its lookups of `HEAD~1` and of `HEAD^{/<text>}`
  for an older commit with exit 1, under `--no-replace-objects` as well;
- which `git` the caller's `PATH` gives;
- a move of `HEAD`, or of the repository at the top, between two reads of one
  judgment.

The owning judge's command and a lane's command start in the caller's
environment, so what a lane's script reads of Git by the caller's variables
is unchanged. An id that passes is a commit's own and dates
nothing, and no check ties a block to the build of its arm, as the entry of
2026-12-28 on the registered target states. No run shows the hold of
`-c core.useReplaceRefs=false` on a Git before 2.42: the cases ran with Git
2.50.1, where the flag and the variable already read the stored object.

**The cases.** In `repository_tests.rs`:
`own_commit_passes_a_commit_s_own_id_alone_with_one_lookup_a_probe`,
`held_show_reads_at_a_commit_s_own_id_alone_and_the_base_log_at_every_name`,
`git_show_reads_the_path_of_the_commit_it_first_resolved`,
`a_lookup_reads_git_s_answer_and_any_other_end_is_a_fault`,
`a_base_that_names_a_path_in_a_commit_names_no_commit`,
`a_base_that_names_a_path_names_no_commit_whatever_stands_at_the_path_with_the_peel`,
`a_base_is_looked_up_under_the_caller_s_locale`,
`a_commit_found_by_a_message_or_named_by_a_submodule_s_entry_names_no_commit`,
`the_git_reads_keep_to_the_root_s_repository_under_variables_that_name_another`,
`a_replace_ref_under_the_repository_s_own_setting_changes_no_read_of_a_blob`,
`a_trace_that_the_caller_set_turns_no_complete_listing_into_a_refusal`,
`each_git_child_of_the_frame_starts_without_the_caller_s_trace_settings`,
`a_commit_object_that_holds_another_commit_s_bytes_is_a_fault_of_each_read`,
`an_error_that_git_reports_beside_a_lookup_s_exit_is_a_fault_and_a_warning_is_none`,
`an_error_that_git_reports_beside_the_listing_or_a_cat_file_end_is_a_fault_and_that_start_the_last`,
`each_git_child_whose_standard_error_is_read_starts_under_the_c_locale`,
`a_path_with_an_empty_a_dot_or_a_dot_dot_component_is_a_fault_ahead_of_the_listing`,
`a_reply_that_is_no_one_record_of_the_path_s_entry_is_a_fault_ahead_of_any_cat_file`,
`a_record_s_id_and_an_id_behind_a_colon_are_held_to_the_width_of_the_first_id`,
`a_symbolic_link_reads_as_its_text_and_an_executable_file_as_its_bytes`,
`a_fault_quotes_at_most_1024_bytes_of_a_reply_and_the_count_of_the_bytes_left_out`,
`a_lookup_whose_line_git_cut_names_no_commit_for_a_tree_or_a_blob_and_no_other_error`,
`a_root_below_another_repository_s_checkout_reads_no_commit_and_no_index_of_that_repository`
and
`a_commit_that_only_a_further_object_store_holds_is_no_commit_of_the_checkout`.
In `command_tests.rs`:
`check_reads_its_base_s_log_at_a_tag_s_id_its_name_a_branch_and_head`,
`check_refuses_a_base_that_names_a_path_in_a_commit` and
`check_ends_as_a_fault_at_a_base_found_by_a_message_past_a_damaged_commit`.
In `report_authority_tests.rs`:
`a_tag_s_id_as_either_arm_withholds_the_bound_verdict_over_a_real_repository`,
`a_tag_s_id_as_either_arm_of_an_earlier_policy_s_campaign_is_not_retained` and
`the_baseline_s_check_is_asked_once_and_its_fault_is_the_report_s_own`.
In `crates/kestrike-tools/src/readiness/command_tests.rs`:
`judge_refuses_each_variable_that_can_point_git_at_another_checkout_ahead_of_any_read`.
