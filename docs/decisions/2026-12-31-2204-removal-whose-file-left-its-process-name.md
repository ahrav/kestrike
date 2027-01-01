# 2026-12-31. A removal of the mark of the boot that finds nothing at its process's name reports by a look, and counts as made only where its file has no link left

A removal of the mark of the boot renames the mark's entry to a name of its
own process, looks at that name and, where the look finds its file there,
unlinks the name (`removed` in `crates/kestrike/src/bind/boot_mark.rs`). Where
that look, or the unlink behind it, finds that the name links nothing, what
the rename carried to that name is gone from it, and the step shows nothing
of which file that was or of where it went. The removal then makes no return
and unlinks nothing. It looks at the mark's name once more and reports what
its steps read:

- its own file stands at the mark's name again: it refuses, in words that say
  that the look found the file there again and nothing was removed;
- another file stands at the mark's name: it refuses in the words of another
  file, behind the words of the step that found nothing at the process's name;
- the look fails: it refuses with the look's error;
- the mark's name still resolves to its file, which has no link left: it looks
  at that name again, as the looks of the lost link do at the process's name,
  and refuses as they do where a look finds another file or the last still
  finds its file;
- neither name links an entry and its file has no link left: the removal
  counts as made behind the directory's sync;
- neither name links an entry and its file still has a link: the removal does
  not count as made, and refuses in words that say that the look at the
  mark's name found nothing either and that the file had a link still.

Each refusal is `BootMarkRefusal::Left` around what the look at the mark's
name gave. It is told in the mark's name, its line opens
`cell-unstopped: the removal's look at cell-unstopped.<pid>.aside behind its rename found nothing there;`,
or the same with `unlink of` in the place of `look at`, and it leaves the
directory unsynced. Each of these lines names its step and speaks in the
past: what a step read can be untrue by the time the line is read, as where
the file is back at the process's name behind the look. The opening ends at
what the step found. It says nothing of the removal's file: where another
writer's entry took the mark's name between the removal's first look and its
rename, the rename carried that entry, and the removal's file never stood at
the process's name.

Until this decision the arm of the look took a name that links nothing for
another file: it made its return, which failed with `return: <error>` where
nothing came to the name since, and it refused in the words of another file
where the file was back ahead of the return. An unlink that found nothing
counted as made behind the directory's sync, though the removal had unlinked
nothing and its file could have a link still.

This ends the case that the decision of the same day on the window of a
removal ([its file](2026-12-31-0848-boot-mark-removal-window.md)) names as no
limit of the design. Every limit that file names stands.

Reason: a line that a removal prints states only what a step read, and behind
its own rename a removal reports itself made only where its unlink of the
process's name was made, or where it read that its file has no link left. A
step that found the process's name linking nothing shows no other file, and a
return over that name can only fail or move an entry that the removal never
read as its own.

The rule of the file that still has a link, with its reason: the removal
unlinked nothing, and a file with a link stands under some name, which the
removal's steps do not show. A writer can bring it from there to the mark's
name or to the process's name, so the removal cannot tell the mark gone from
the directory, and its caller would go on as behind a removed mark. A link
count of 0 is another state: the kernel links no file again whose count fell
to 0, so the file is gone from every name, which the looks of the lost link
count as removed already. Behind the refusal the next admission judges what
stands at the mark's name and at each process's name.

Rejected: a return behind the look at the mark's name, which would move an
entry that the removal did not read; an unlink of the file where a look
finds it at the mark's name again, since a removal never unlinks the mark's
name; and `Mappings::discard_in` for the removal's unlink, whose `NotFound`
is the unlink's or the one of the directory's open behind a made unlink, so
a line would say of a made unlink that it found nothing. The removal makes
the unlink as a step of its own and syncs the directory behind a made one.

Limits: the two ends of a removal ahead of its rename, a mark's name that
links nothing at the first look and a rename that finds nothing to take,
look at the mark's name alone. Such a removal has put nothing at the
process's name, so it has no file of its own to look for there, and what
another writer moved to that name the next admission judges. An entry that
reaches the process's name behind the step that found nothing there stays at
that name, where a return would have carried it to the mark's name. Where
another writer's mark is renamed over the mark's name between the first look
and the rename, the removal's own file has no link left; where that mark is
then moved on ahead of the look at the process's name and the mark's name
links nothing at the removal's look, the removal counts as made, and the next
admission judges the other mark where it stands then.
