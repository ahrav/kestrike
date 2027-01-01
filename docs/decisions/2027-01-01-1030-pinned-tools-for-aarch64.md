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
  and the other two hold no machine code. Each `quint run` of the lanes names
  `--backend typescript` and each `quint verify` names `--backend tlc`, so
  Quint's evaluator in machine code is not fetched.
- **A judge takes the trees of either architecture, and never one of each.** The
  digest of the JDK's tree decides which one a Quint record is held to, and the
  tree of Node.js then has to be that one's. That holds for a single run and for
  each shard of a join by itself, so the two shards of a join can differ. The
  TLC judge takes the JDK tree declared for either.
- **A receipt says which one ran, by the trees.** The pin lines of the JDK and of
  Node.js name `aarch64` behind the version where the record's trees are that
  one's, whatever host wrote them, and the judge refuses a run whose lines and
  trees disagree. A line with no name is one of x86-64. A joined shard of
  aarch64 is named in its line and in its manifest's entry. The TLC lane's pin
  line has the digest of its JDK's tree, which is one architecture's.
- **On x86-64 the form of each receipt stays, and not each byte.** A receipt
  binds the digests of the judge's sources and of the declaration, which move
  with this change as with each change of either. A stored run is judged again by
  the commit that made it.

Where the values come from: each `sha256` is the publisher's own, from
`SHASUMS256.txt` of the release at nodejs.org and from the `.sha256.txt` file
beside the archive of the JDK. Each `install` is the digest of the tree that the
archive unpacks to, which `judge-quint installed` computes and compares and, at a
difference, names; the two x86-64 archives, unpacked in
the same way, have the digests that the declaration already held.

This adds to the entry of 2026-12-31 on Node.js v24.24.0: what that entry owes
at a change of the member, a run of the lane's install on a cold cache, is owed
on a host of the architecture whose archive changes.

What stays open: no hosted job runs on aarch64 with these tools, so the members
are held by a run that an author makes there.
