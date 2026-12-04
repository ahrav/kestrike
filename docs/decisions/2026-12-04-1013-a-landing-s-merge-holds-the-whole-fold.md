`scripts/fold-decisions.py --joined` holds the commit at `HEAD` to the whole
fold where it is a landing's merge: there an entry file with no bullet in the
record is refused by name, and every other commit passes with its waiting
files named. A landing's merge is a merge commit whose first parent is a
commit of `origin/main`'s first-parent line or a merge commit whose first
parents reach that line through merge commits alone; what either side changed
plays no part, so the merge of a head that already held `main`'s tip is one,
and so is the merge that `origin/main` itself names. A merge commit that
stands on a head's own commit is the head's, of `main` or of another head, and
its files wait. `scripts/test-agent-hooks.py` runs the mode on its checkout
outside a `pull_request` run and writes the verdict into its log; in a
`pull_request` run the checkout, the test merge, stays held to
`--base HEAD^1`. Reason: `--check` passes a record that is the fold of a part
of the entry files, since a head brings its files unfolded, so it passes a
landing's merge whose fold was left out, and it was the one check that the
gate of a landing ran on the record. The merge 4ff34363987e on `main` is such
a merge: it holds three entry files with no bullet. A landing's merge and a
pull request's test merge have one shape, and Git cannot tell an unfolded one
from the other, so the run's event names the test merge. The first parent
names the landing's merge and not the side merged in: the rule of `--landing`,
a second parent that `origin/main` does not hold, passed the merge on `main`'s
tip in the `push` run, where `origin/main` holds both parents, and refused a
head that merges another head, which no fold of its own can satisfy beside
`--base`. The rule reads `origin/main`'s first-parent line as `main`, which it
is while each landing makes a merge commit, so a landing merges with
`--no-ff`: where `main` moved forward to a head's merge of `main`, the head's
commits stand on that line, the parents mirror those of a landing's merge,
and the tip that passed the gate as a head's merge is refused in the `push`
run until the next landing folds. The mode reads the commit and never the
work tree, so an entry file that no commit holds yet fails no run on the tip
of `main`.
