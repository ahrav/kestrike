# 2027-01-01. The Quint tools hold a Node.js archive for AArch64 as well

The `node` member of `verification/quint/expected.json` gains the member
`aarch64`. It names the linux-arm64 archive of the same release, v24.24.0, the
checksum that the release's own `SHASUMS256.txt` gives for it and the digest of
its installed tree. An AArch64 host installs from that member, and an x86-64
host from `node` itself. The version is one for both.

Reason: the lane `long-run` starts the pinned Quint since the replays of its
selection make their own traces. With the x86-64 archive alone, the lane's
install ended at its step `npm` on an AArch64 host, ahead of the first case, so
such a host gave no long run at all.

A host needs one whole pin of its own architecture: the URL of an archive whose
name holds the architecture's word, `linux-x64` or `linux-arm64`, the archive's
checksum and the digest of its installed tree. `lane-read quint-prefix`, which
names the cache entry, and `lane-read quint-archives`, which lists the fetches,
both refuse a registry without it, so the lane takes no cached tree and fetches
no archive of another architecture. Without that read such a tree passes the
comparison with the x86-64 digest, and the lane ends at the first start of
`node` with the system's error for a wrong binary.

The JDK stays the x86-64 one. Only the lane `quint` starts it, and that lane
runs on x86-64; `long-run` compares its tree and starts nothing of it. The
judge of the lane `quint` therefore goes on comparing a record with the
member `node` itself.

The digest of the installed tree is the one that the lane's install stated on
AArch64 Linux when it refused the staged tree under a made-up digest, on a
cache that held no installation of this pin. The package tree that `npm ci`
installs there has the digest that `quint.install` names, as on x86-64.

A change of the release therefore changes two members and owes a run of the
lane's install on each of the two architectures.
