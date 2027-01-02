# 2027-01-02. The no-Python rule's readers of a range and of a tree hold nine more points of what Git answers and of what a source spells

Nine points that a second reading of the rule's range and tree readers left
are closed. Each is a change of what the tool `no-python` refuses, reads or
waits for, in `crates/kestrike-tools/src/tools/no_python/`. Every verdict of
the rule on the tree this was made on stays as it was, and so do the rule's
four entries, their arguments and their exits.

1. **The commits at which a shallow base's history ends are counted twice
   (`chain` of `range.rs`).** Behind the list that
   `git rev-list --max-parents=0 BASE` gives, `chain` asks
   `git rev-list --count --max-parents=0 BASE` and gives the range no verdict
   where the list names another count of commits. Reason: the list has no mark
   of its end, and with one of two ends lost the cut at that end went unread,
   so a commit below the base could be judged. A list and a count that come
   short by the same commits agree; no Git that ends well and answers short
   was found.
2. **The two listings of a range are compared as Git gave them, and a listing
   that holds a line ends with a line feed (`chain`).** Reason: the comparison
   held each commit with its first parent alone, so a second listing that lost
   a merge's second parent compared equal, and so did one that lost its last
   byte.
3. **A char literal as the last piece of a repetition of a `use` joins no
   turns (`launches` of `rule.rs`).** In `use crate::{G $(as TOOL, P 'a')+};`
   the `as` of the next turn casts the literal, so `P` gains no name. Reason:
   the reader took the word ahead of the literal for the one renamed and
   refused a source that starts nothing. The import without the literal keeps
   its finding. This is the one place where a source that was refused passes.
4. **A constant's value is read behind a call inside a call (`valued` of
   `rule.rs`).** Where a macro's call that holds a value which names the
   interpreter stands inside another call, and the search behind the inner
   call ends at no `=`, the value is searched behind the outer call, and so on
   outward: `const P: ty!(id!(= "python3";); ignored) = "/usr/bin/python3";`
   is a finding at its own line. A declaration inside the outer call takes no
   value from behind it. Reason: the tools guide states that a constant's value
   is read behind a type that a macro's call spells.
5. **A case holds that a commit's message is never held (`tree.rs`).** It reads
   two commits of one header and messages of two lengths under the count of
   the library's test allocator. No line of the reader changes for it.
6. **A line of a range's listing is refused ahead of a list of its fields
   (`chain`).** The commit's id is checked first and each parent as it is
   taken. Reason: a line of empty fields was gathered whole ahead of its
   refusal.
7. **The wait for a killed Git is cut to its grace (`stopped` of `tree.rs`).**
   Each pause is the lesser of the doubled pause and what is left of the grace,
   read on a clock that a case can give, and a signal that fails is followed by
   no pause. Reason: the last pause could pass the grace, and the case that
   held the wait counted polls, which a single sleep of the whole grace
   passes. `exited` of the same file keeps its loop, which can sleep one pause
   past its limit: it waits for a child whose streams have ended and that got
   no signal, under the limit of a child's sign, and its end past the limit is
   the same refusal as at it.
8. **A read behind the last reply of a batch that a signal interrupts is made
   again (`last` of `tree.rs`).** A byte behind the last reply stays a
   refusal, for commits as for files, which two cases now hold. Reason: every
   other read of the tool is made again.
9. **`header` returns behind an empty first line (`tree.rs`).** A stored
   commit that opens with an empty line has no header, and what is kept of it
   is that line feed. Reason: the function read on into the message, against
   its own text. The list of the errors of `read_within` names the Rust source
   whose pieces and lists pass their room or get no memory.

Three further points of the same reading are about memory that the tool asks
for and could do without. They stay as they are: none changes a verdict and
none was measured.

The decision on a start inside a macro's call stands in a file of its own,
[a start inside a macro keeps its line](2027-01-02-1031-a-start-inside-a-macro-keeps-its-line.md).
