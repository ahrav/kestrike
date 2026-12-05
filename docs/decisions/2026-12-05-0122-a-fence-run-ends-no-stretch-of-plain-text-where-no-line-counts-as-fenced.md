Where no line of a text counts as fenced, the readiness check ends the
wrap of a code span at a line that a fence run leads and keeps, over
that line, what it holds of the text above: a code span behind the line
still stands behind a tag or a comment opener of the lines above it,
back to the last blank line. The cost is a refusal the page gives no
cause for: under a line with a tag, a fenced block and then a line with
a code span that names a source file, with no blank line between them,
the check refuses that line, where the page ends the paragraph at the
fence. Reason: in such a text the scan cannot tell a fence from a line
of a raw HTML block or of a comment block, where the page opens no fence
and pairs no backtick. There the page showed whole a path that the scan
read as code a tag splits, and the entry was asked for no anchor. A
refusal that a blank line cures is the cheaper error of the two, and
telling the two cases apart needs the page's raw HTML blocks, which the
scan does not model. No committed runbook holds such a line.
