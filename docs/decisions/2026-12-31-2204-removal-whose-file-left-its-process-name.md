# 2026-12-31. A removal of the mark of the boot whose file left its process's name reports by a look, and counts as made only where the file has no link left

A removal of the mark of the boot renames the mark's entry to a name of its
own process and looks at that name (`removed` in
`crates/kestrike/src/bind/boot_mark.rs`). Where that look finds that the name
links nothing, a writer moved the removal's file away behind the rename. The
removal then makes no return and no unlink. It looks at the mark's name once
more and reports what its two looks read:

- its own file stands at the mark's name again: it refuses, in words that say
  that the look found the file there again and nothing was removed;
- another file stands at the mark's name: it refuses in the words of another
  file, behind the words that its own file left the process's name;
- the look fails: it refuses with the look's error;
- the mark's name still resolves to its file, which has no link left: it looks
  at that name again, as the looks of the lost link do at the process's name;
- neither name links an entry and its file has no link left: the removal
  counts as made behind the directory's sync;
- neither name links an entry and its file still has a link: the removal does
  not count as made, and refuses in words that say that its looks found the
  file at neither name while it had a link still.

Each refusal is `BootMarkRefusal::Left` around what the look at the mark's
name gave. It is told in the mark's name, its line opens
`cell-unstopped: the removal's look at cell-unstopped.<pid>.aside behind its rename found nothing there, so the file this process laid or read had left that name;`,
and it leaves the directory unsynced. Each new line names the look and speaks
in the past: what a look read can be untrue by the time the line is read, as
where the file is back at the process's name behind the look. Until this
decision the arm took a name
that links nothing for another file: it made its return, which failed with
`return: <error>` where nothing came to the name since, and it refused in the
words of another file where the file was back ahead of the return.

This ends the case that the decision of the same day on the window of a
removal ([its file](2026-12-31-0848-boot-mark-removal-window.md)) names as no
limit of the design. Every limit that file names stands.

Reason: a line that a removal prints states only what a look read, and behind
its own rename a removal reports itself made only where its looks found its
file at neither name with no link left, or where it unlinked that file
itself. A look that found the process's name linking nothing shows no other
file, and a return over that name can only fail or move an entry that the
removal never read as its own.

The rule of the file that still has a link, with its reason: the removal
unlinked nothing, and a file with a link stands under a name that the removal
did not read. The writer that moved it there can bring it back to the mark's
name or to the process's name, so the removal cannot tell the mark gone from
the directory, and its caller would go on as behind a removed mark. A link
count of 0 is another state: the kernel links no file again whose count fell
to 0, so the file is gone from every name, which the looks of the lost link
count as removed already. Behind the refusal the next admission judges what
stands at the mark's name and at each process's name.

Rejected: a return behind the look at the mark's name, which would move an
entry that the removal did not read; and an unlink of the file where a look
finds it at the mark's name again, since a removal never unlinks the mark's
name.

Limits: the two ends of a removal ahead of its rename, a mark's name that
links nothing at the first look and a rename that finds nothing to take,
look at the mark's name alone. Such a removal has put nothing at the
process's name, so it has no file of its own to look for there, and what
another writer moved to that name the next admission judges.
