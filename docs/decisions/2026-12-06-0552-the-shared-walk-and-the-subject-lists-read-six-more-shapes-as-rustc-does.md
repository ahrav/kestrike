The shared walk of `scripts/verify-receipts.py` and the lists of
`scripts/subject-lists.py` read six more shapes of Rust source as rustc 1.99.0
reads them, each with a case that failed first in
`scripts/test-verify-receipts.py` or in `scripts/test-agent-hooks.py`. An
`include!` of a file that cannot be read adds no item and takes none from the
scope that holds the call, where one such file ended the read of the scope. An
included file owns its directory: an item of it has its file there, a block of
it its directory there, and a `path` value of it is relative to it, where the
walk took all three from the scope that includes. A file that a `path` value
inside `cfg_attr` and the item's name both give is walked once as an owner of
its directory and once as none. A shebang line is passed over ahead of a
file's inner attributes. In the words of a comment or a literal the lists read
a character outside ASCII that continues no identifier as a blank, so a path
starts behind a quotation mark and a dash between two paths leaves two. The
lists load the lexer of `scripts/judge-rc11.py` behind the script when they
start, and a fault of either load ends the program with 2. This entry amends
`docs/decisions/2026-12-06-0045-the-subject-lists-take-their-code-and-their-mod-items-from-the-walk-of-verify-receipts.md`
in one sentence: an item of an included file is an item of the place that
includes it, and its file is looked up from the directory of the included
file. No row of `verification/kani/subjects.json` or
`verification/loom/subjects.json` moves, and `admit` credits the regression
tests it credited. The walk weighs no `cfg` on the way to a test but
`cfg(any())` and `cfg(false)`, as before: it credits a test under conditions
that no build meets together. Reason: none of the six shapes stands in the
tree, so no verdict moves, and each cure closes a place where a later file
would be read otherwise than the compiler reads it, with a subject dropped
from a list without a word or a regression test credited at a file that rustc
does not compile as that module. An `include!` target that cannot be read is
passed over and not refused because rustc refuses a build that compiles the
call, so a tree that builds holds it behind a condition, and the refusal took
the items beside the call from the lists. The lexer's fault names the lexer
and not the script, since the line is what an operator acts on.
