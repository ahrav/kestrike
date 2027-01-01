# 2027-01-01. A supervisor's child serves under the values its supervisor holds, or does not serve

A supervisor of an owner loaded the configuration once and gave each child the configuration's path alone.
Each child loaded the file again and served under whatever its own load named: the state directory, under
that directory's owner lock, the volume that directory's mappings recorded, the host's number, the instance
of the host's own attachment and the count of the drive's owners. A configuration changed under a running
unit, or a volume bound anew under it, moved the next child to other values with no line and no status to
show it, while the supervisor went on with its own: its record, its lock and its one read in the first
directory, its agent's seals under the first host's number, its one check of the assignment against the
first instance, and the statuses of the first ranges alone. Three choices close it.

**The supervisor hands over the five values it holds, and the child refuses where its own load differs.**
The supervisor writes them into each child's command line, as
`--state DIR --volume ID --host N --attachment I --owners K` behind the words it wrote before. The child
loads the file at the path as before. Where its own load names another state directory, host, instance or
count of owners than the handed one, it ends right behind the admission of the configuration's places,
ahead of its key file, of the supervisor's record and of the owner lock, with one line that names the
first of the four that differs, by both values. The state directory is compared first, so nothing of
another directory is read for a later comparison. Where the mappings of the state directory record another
volume than the handed one, the child ends right behind their read, ahead of the store's open and of the
owner lock, with one line that names both volumes. Reason: a configuration changed under a running unit
then stops the unit where an operator sees it. It is neither followed silently, as it was, nor ignored
silently, as it would be by a child that took its values from the supervisor and loaded nothing.

**The five are the values a supervisor holds from its own load, and no other.** A search of the owner
program's `supervise` and of the supervisor's shell found these five and nothing else that a supervisor
takes from the configuration or the mappings. The tree already refuses the last three ahead of a planned
roll, in a serving owner's reread of its file (`reread` of `run/tenure.rs`); this carries that rule to an
end that is not planned. The file's table, Region and clock source stay with that reread alone: the
supervisor holds none of them. The host key and the assignment of the supervisor's one read are verified
anew by each child, under the owner lock.

**The refusal ends with status 2.** That is the status of a refused configuration. The supervisor's table
reads it as its last end and starts no child behind it, its record holds the child's `end` line with
`exit=2`, the word `supervise` ends with status 2, and the unit does not restart on it
(`RestartPreventExitStatus=2 9`). Reason: no restart changes the file or the mappings back, so the next
start is an operator's, which is what status 2 says of every refused configuration.

What stays as it was: a child under a configuration and mappings that did not change in one of the five; a
child under a file changed in any other value, which starts and plans from the file as it stands; and a
`run` that no supervisor started, whose command line hands it nothing.

Limits. The directory is compared by its path as the two loads hold it, by its components. A directory
exchanged under one path is not seen, as for the owner lock of the lab's other words.

This replaces no decision.
