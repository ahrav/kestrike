# 2027-01-01. What stays open of the hosted review's workflow, and what its "no finding" does not show

The hosted review runs by `.github/workflows/claude-code-review.yml`. Four
of its gaps are known and stay open, since each repair changes that file and
no change of it is part of this work. This entry says what they are, so that
nobody reads a review as more than it is.

**What the reviewer can load from the head.** The pinned action takes nine
paths at the root from the base branch, `AGENTS.md` among them, and none
below it. The reviewing program loads a folder's own `AGENTS.md`,
`CLAUDE.md` or rules when it reads a file of that folder. So a head that adds
such a file below the root, or whose own guide the action copies under
`.claude-pr/`, can hand instructions to the review of itself. This was read
in the action's source at its pin and in the program's own documentation; no
run was made. `main` holds no such file below the root today. The repair is a
setting that leaves those files out, with a case of the suite.

**What the format step can read.** The step runs rustfmt over the changed
Rust files. rustfmt looks for its configuration in the folders above a file
and follows a declared module to its file, so the step can read a file
outside the checkout.

**What goes into the summary without the inline tool's filter.** A finding
that has no changed line is written into the one summary comment. It does not
pass the redaction that an inline comment passes: the step that posts it
holds it against the job's own token alone. A tool for it is written and
lands only with its caller, which is a line of the workflow. Without the
caller it would redact nothing.

**What can be lost or misplaced.** A finding that only a rename or a change
of mode reaches has a place by the rule's general words alone: they send a
change that the diff shows with no line on either side into the summary, and
the examples they give are an empty file and a binary file. A comment on a
deleted line can name another deleted line, where the host's diff starts at
an older base. A summary over the host's limit, or a review step that ends
with no output, posts nothing.

Reason: two rules that would bar a landing where a summary and its inline
comments disagree were weighed too, and left out. They change nothing that
the review reads or posts. On the pull requests of 28 December to 1 January
each summary counted as many new findings as stood inline. That is what
happened, and it does not prove a gap closed.

What follows: a hosted review with no finding is one read by one reader. No
record, no row and no page takes it as showing that one of these gaps was
without effect in that run. Each gap leaves this entry with the change of the
workflow that closes it.
