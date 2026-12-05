The readiness check reads the own text of a comment or a tag that holds
a line end, `decoded` with its line ends dropped, and holds the line it
opens on as unread where that text names a source file. It reads that
text one way, where the gate of a line reads three: a name that stands
whole in the tag, as written or decoded, stands whole in that reading
too, and a reading that keeps the line ends adds a name only where a tag
inside a quoted value splits it, on a line the check already refuses,
for its `<` or for a code span behind the line the tag opens on. A
comment over several lines is read like a tag, so one that
names a source file is refused where it read as a citation, as a comment
on one line already was. A `<` inside a code span of a line whose spans
the scan can tell opens no tag. Reason: the lines of a tag behind its
first hold no `<` and passed as plain text, so an address in an `href`
there, or one with the line end inside it, linked a source file with no
anchor asked and no broken link listed. Without the rule for code spans
the check would refuse two commands on two lines that the page shows as
code, a redirect `<` in the first and a redirect `>` in the second. The
cost that stays: the check reads a tag from a `<` to the next `>`,
whatever stands between, so where no line of a text counts as fenced a
redirect `<` outside a code span and a redirect `>` on a later line,
with a source file named between them, are refused, inside a fenced
block too. Such a text already holds each line of a fenced block to
plain text, and no committed runbook holds a `<` and a `>` so placed.
