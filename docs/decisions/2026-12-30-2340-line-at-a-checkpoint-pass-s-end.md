# 2026-12-30. An owner writes one line at each checkpoint pass's end

At each end of a checkpoint pass an owner writes the line
`kestrike-owner: run: pass:` on standard error. It holds the pass's
number, whether it published or why it did not, its time, its cut, the
journal's head, the members copied and the blocks that a checkpoint may
lie behind the head.

Reason: a record of a measured run has to count the passes beside its
fills and the journal blocks that they write, and an owner said nothing
of a pass that ended with no publication.

The duties keep the last two ends and the run's hook reads them each
10 ms, so a turn does no more work. A pass whose site names no reason
reads `no:stopped`, so none can read `yes` by a forgotten word.
