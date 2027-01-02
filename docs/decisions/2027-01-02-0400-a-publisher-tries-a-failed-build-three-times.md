# 2027-01-02. A publisher refuses a head at the third failure of its build

**The publisher counts the failures of a head's two build steps together and
refuses the head at the third.** A compiler that the kernel ended, a full disk
and a failed download end `cargo build` and the archive step with the exits of a
head that does not build, and no exit tells them apart. One of them had the
publisher skip a sound head until the next head came or a person restarted it,
and the hosts swept the older build meanwhile.

The first two failures end their pass as `failed`, with the reason in the
record, and the next pass tries the head again. The report flags `failed` and
`refused` alike, so a person sees the first failure as early as before. What is
given up: a head that does not build costs two builds more.

**Each other cause still refuses at once.** A dirty checkout, a build that wrote
no binary, an archive of another revision and one past its bound read the same
on a second try, or wait for a person.

**The count belongs to the head and to the process.** A new head begins at none,
and so does a restart, which is how a person asks for another try.

Rejected: to look for the words of a full disk or a failed download in what the
step wrote. They are the words of Cargo, the linker and the kernel's own log,
and a cause that no list names would skip the head again.
