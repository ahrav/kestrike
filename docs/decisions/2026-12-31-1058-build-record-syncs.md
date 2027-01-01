# 2026-12-31. The build record's writer syncs its text and its directory

`build-record write` syncs the text of its record ahead of the link that
gives the record its name, and syncs the record's directory behind the
removal of `build-record.writing`. This amends the entry of 2026-12-30
under "Failover rollout" in [Decisions](../DECISIONS.md) that opens "The
tool `build-record write` makes one release build of the seven programs
a release ships" (BUILD-RECORD).

Choice (5) of that entry reads, from its words "the text goes" up to
the choice's own reason: "the text goes to a new file of the name
`build-record.writing` in the directory, which is synced, linked at
`build-record`, a name at which no entry may stand, and then removed,
and the directory is synced behind the removal, so the record's name
stands only behind a whole write of synced bytes, and a run that ended
0 has synced that name as far as the file system keeps a synced file
and a synced directory; the run syncs no output and no directory above
its own, and a power loss ahead of the directory's sync can leave
`build-record.writing` beside no record, or neither name, while a
record that it leaves is whole." Reason: with no sync ahead of the
link, the record's name could stand, behind a power loss, over bytes
that never reached storage, and the choice said without a limit that
the name stands only behind a whole write.

Choice (6) of the same entry lists what the reader refuses whole, at
status 2 with nothing on standard output. The list gains one item at
its end and closes: "a second set of one digest, a set that no output
of the record prints and a last line that no line feed ends." Reason:
the reader refuses such a record, and the list did not name it.

Every other word of that entry stands, the reasons of both choices
among them.

In the entry of 2026-12-25 under the same heading that opens
"`kestrike-inspect format-set` prints a build's declared format set"
(DECLARED-SET), the sentence "A build earlier than the word answers it
with `unknown argument format-set`, and its set stays unread by the
word" reads "A build earlier than the word `format-set` answers it with
`unknown argument format-set`, and its set stays unread by the word":
the word is `format-set`, which the quoted answer names, and the word
named nearest ahead of the sentence is `format-compare`.
