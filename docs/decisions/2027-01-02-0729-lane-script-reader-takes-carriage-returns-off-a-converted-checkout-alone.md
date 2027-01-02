# 2027-01-02. The reader of the lane script takes the carriage returns off a converted checkout alone, and reads the commit to tell one

`script_names` of `crates/kestrike-tools/src/selector/check.rs`, the
reader of the lane script's placed names in
`bash scripts/tool.sh select-tests check`, takes a carriage return that
stands directly ahead of a line feed as part of that line's end under
two conditions, where it asked for one:

- every line feed of the script in the checkout has a carriage return
  directly ahead of it, as before; and
- the commit that the checkout stands at holds the script with a line
  feed that has no carriage return ahead of it.

The reader asks Git for the second one, and only where the first
holds: `committed` reads the blob of `scripts/rust-lane.sh` at `HEAD`,
through the checkout's own repository and no repository above its top.
Where both hold, the carriage returns are the checkout's conversion,
and the reader reads the script as the commit holds it. Where the
commit holds a carriage return ahead of every line feed too, they are
the script's own. Bash keeps each one in its line, so a list on one
line declares nothing, a command's last word is another word, and the
lane runs no test by those names: the reader keeps them as characters
and the check refuses the names.

A script with such line ends that no commit of the checkout holds
gets the same reading: a top that is no repository, a repository that
stands at no commit, and a commit without the script. No commit shows
there that a conversion wrote the carriage returns, so the reader
takes none off.

The invariant: a name earns placement credit only where Bash runs the
line that holds it in the script as its commit holds it.

The reader turns down more than it did and nothing less. Its reading
changes in one state and in no other: a lane script whose every line
feed has a carriage return ahead of it, and which the commit at `HEAD`
holds in that form or does not hold. There the names that a list or a
command of the script placed are now refused, since each such line
ends in a carriage return for Bash. A converted checkout, and every
script with a line feed that has no carriage return ahead of it, is
read as it was read, so what the check refused there it still
refuses.

Reason: the entry of 2026-12-21 in [Decisions](../DECISIONS.md) on
this check says that a list with text alone glued behind its closing
parenthesis leaves its line with no declaration. The entry of
2026-12-28 that opens "The reader of the lane script's placed names"
took the carriage return off for a checkout that converts line
endings, and read a script that its commit holds in that form the
same way. Such a commit passed the check with lists that no shell
runs: Bash's own syntax check refuses that script.

What it costs: one start of Git in a check over a script whose every
line feed has a carriage return ahead of it, and none in any other.
A check over a converted checkout needs Git and the checkout's
repository, as the check's listing of tracked files already does.

This replaces one sentence of the entry of 2026-12-28, under its
limits: "the reader does not tell a script that a checkout converted
from one that its commit holds with CR LF at every line, and reads
both without the carriage returns". The rest of that entry stands: a
second carriage return ahead of a line feed, one inside a line and one
at the script's end stay characters of their line, a script of mixed
line ends keeps every one, and the measure tick's rule reads the
script by its own bytes.

Not shown, and read as stated here:

- The reader compares the commit at `HEAD` and not the index. A script
  that was given such line ends in the checkout and is not committed
  yet passes until its commit holds them.
- The reader asks whether the commit holds a line feed with no
  carriage return ahead of it, and not whether the checkout is that
  commit's script with each line end converted. A checkout that
  differs from its commit in more than its line ends is read by its
  own text, as an unconverted one is.

The case
`a_lane_script_committed_with_cr_lf_earns_no_placement_and_a_converted_checkout_does`
of `crates/kestrike-tools/src/selector/check_tests.rs` holds the four
readings over one list: a commit that holds the carriage returns, a
checkout that Git wrote under `core.autocrlf=true` from a commit of
line feeds, a repository whose commit holds another file alone, and a
script in no repository. The second places the keeper's name, and the
three others leave it unplaced.

Rejected:

- Reading the script from the commit in the place of the checkout. The
  check then judges no edit that is not committed, and an author runs
  it ahead of the commit.
- The listing `git ls-files --eol`. It names a blob with one lone
  carriage return as no text, and reads the index.
