# 2027-01-01. The pinned JDK and Node.js have an archive for aarch64

`verification/quint/expected.json` and `verification/tlc/expected.json` declared
one archive of the JDK, and the first one of Node.js, each built for x86-64. On
an aarch64 Linux host the lanes `long-run`, `quint` and `tlc` installed them,
could not start them, and ended ahead of their cases. `java` and `node` have a
member `aarch64` now, with the `url`, the `sha256` and the `install` of the
archive for that architecture. Their own members stay those of x86-64, byte for
byte.

- **A host takes the archives of its own architecture.** `lane-read` and the
  judges' word `installed` read the host from the architecture that the tools'
  binary was built for. The lane's script did not change. On x86-64 each cache
  entry keeps its name, its archives and its sums.
- **No host takes another architecture's archive.** A declaration with no
  `aarch64` member, and a host of a third architecture, fail where the lane asks
  for the name of its cache entry, ahead of any fetch. The second is named:
  `the pinned tools are declared for x86_64 and aarch64, and this host is ...`.
- **Apalache, Quint's package and the TLA+ tools jar stay declared once.** The
  archive of Apalache 0.62.1 holds its solver for Linux on both architectures,
  and the other two hold no machine code. The lanes start Quint with
  `--backend typescript`, so its evaluator in machine code is not fetched.
- **A judge takes a record of either architecture, and never of both.** The
  digest of the JDK's tree decides which one a Quint record is held to, and the
  tree of Node.js then has to be that one's. The TLC judge takes the JDK tree
  declared for either.
- **A receipt says which one ran.** The pin lines of the JDK and of Node.js
  name `aarch64` behind the version, and so do the line and the manifest's entry
  of a joined shard. A receipt of x86-64 keeps its bytes. The TLC lane's pin
  line has the digest of its JDK's tree, which is one architecture's.

Where the values come from: each `sha256` is the publisher's own, from
`SHASUMS256.txt` of the release at nodejs.org and from the `.sha256.txt` file
beside the archive of the JDK. Each `install` is the digest that `judge-quint
installed` prints of the unpacked archive; the two x86-64 archives, unpacked in
the same way, have the digests that the declaration already held.

This adds to the entry of 2026-12-31 on Node.js v24.24.0: what that entry owes
at a change of the member, a run of the lane's install on a cold cache, is owed
on a host of the architecture whose archive changes.

What stays open: no hosted job runs on aarch64 with these tools, so the members
are held by a run that an author makes there.
