# 2026-12-31. Seven passages of the entry on the review's diff step are corrected here

This corrects sentences of one entry under "Tooling" of
[the decision record](../DECISIONS.md), the entry of 2026-12-20 that opens
"The step `Diff of the reviewed commits`", and leaves the entry in place.
Each bullet quotes the entry's words and says what holds in their place.

- "behind a pull request's merge the base branch's tip holds the head, so
  a rerun of the job read the head as the merge base, passed with empty
  diffs and posted a summary with no finding for a change that the run did
  not read". When the base tip holds the head after a merge, the head is
  the merge base. Before the entry's change a rerun could proceed to
  review with empty diffs. The changed step exits before its fetch.
- "`--no-renames` and `--ignore-submodules=all`, and a `sed` program".
  The format case runs this command with a `.gitmodules` that sets no diff
  option. The text check requires `--ignore-submodules=all`, and a control
  removes it.
- "an option that those lists do not hold", on `skip_children`. It is an
  option on which the listing of `rustfmt --help=config` of the pinned
  release prints no line.
- "so every finding has a place behind at most two refusals". A finding
  with a first anchor has a place after at most two refusals.
- "a finding on a change that the diff shows with no line on either side,
  such as an empty file that the diff adds or deletes or a binary file,
  goes into the summary with no inline call". A finding on a change
  without lines on either side, such as an added or deleted empty file or
  a binary file, goes straight to the summary.
- "that is no finding in unchanged code, which keeps its anchor on the
  changed line that reaches it". An unchanged-code finding names its
  location and anchors to the changed line that reaches or fixes it.
  Without such a line the prompt specifies no place.
- "to the three regular files, the renamed one under its new name", on the
  case of the format step's list. The case holds the list and the
  arguments to four regular files, `line\nfeed.rs`, a name with a line
  feed, and the renamed one under its new name among them.

Reason: each was read again on 31 December 2026 and said more or other
than the workflow and its cases show.
