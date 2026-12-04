A `bind` unit test whose fixture builds on a property of the host that the
test process cannot set reads the property first and states it in a comment,
and the export fixture of `bind::identity_tests` takes the first base
directory that holds it: the temporary directory, then `/dev/shm` where that
is a tmpfs. A base holds the fixture where its file system lists in an order
the fixture can build on and, for an order by name, where the making finds
enough other names between the namespace's and the partition's. Where
neither base holds it, the two cases that run the fixture report that they
did not run and assert nothing, as the walk's case of
`bind::joined_threads_tests` does outside the initial user namespace. The
other options were to try partition names until one lists after the
namespace's, to place the fixture under `/dev/shm` on every host, and to
fail the two cases at a premise where no base holds the fixture. Reason: on
a file system that lists by a hash of the name keyed per file system, as
ext4, the order of the fixture's names is fixed for that file system, one
seed in seventeen lists the namespace's name behind all sixteen partitions',
and a second premise of the same branch, enough other names between the two,
fails on further seeds whatever partition is taken, so more names move the
failure and do not end it. A tmpfs lists by the order of creation, which the
fixture sets; on Linux 6.18, where this was run, the newest entry lists
first. A tmpfs of Linux 6.6 to 6.13 is understood to list the oldest entry
first and to give a new entry no earlier place, which the fixture cannot
build on; that was not run, and it is the reason a host whose temporary
directory passes today keeps it. The fixture reads that order apart from the
one it builds on by slots, which a small directory does not show: among two
thousand entries it removes the first-listed and finds whether a new entry
comes to list first. Each order that no build exists on is fixed for the
host, so a case that failed on it would fail on every run there and say
nothing of the check it tests; the release kernel of Ubuntu 24.04 is 6.8, so
a host of that release whose temporary directory has one of those seeds has
no base. A case that reports and asserts nothing can pass where a fault of
the fixture's own readings hides both bases, which is the cost taken: the
readings are of the listing alone, and a host that holds the fixture under
either base still runs the case. The by-name branch was not run on a real
file system for this change: the host that made it has no ext4, and the
change was shown with the fixture's own listing sorted as such a file system
sorts it.
