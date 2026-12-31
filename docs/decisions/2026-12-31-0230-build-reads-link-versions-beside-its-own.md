# 2026-12-31. A build may read link versions beside the one that it writes

A build may read versions of the link between an owner process and its
host's agent beside the one that it writes, later ones among them. An agent
refuses a status for its version only where the agent's build does not read
the version that the owner writes. A status of a version that it reads still
has to pass the checks of its length and of each field. Reason: the readers
move one release ahead of the writer (the entries of 2026-12-29 and
2026-12-30 on the host report in `docs/DECISIONS.md`), so the build ahead of
a writer of version 17 reads versions 10 to 17 and its agent refuses no
status of the later owner for its version.

This narrows the entry of 2026-12-25 on the format check of the link. Its
sentence "A build reads the one link version it writes until it seals the
next one" states the builds of that day. The restart order that it rests on
is owed only where the agent's build leaves the owner's version unread.
