# 2027-01-01. The Quint tools hold a Node.js archive for AArch64 as well

The `node` member of `verification/quint/expected.json` gains the member
`aarch64`. It names the linux-arm64 archive of the same release, v24.24.0, the
checksum that the release's own `SHASUMS256.txt` gives for it and the digest of
its installed tree. A host installs from the member that bears the name of its
architecture, and from `node` itself where there is none. The version is one
for both.

Reason: the lane `long-run` starts the pinned Quint since the replays of its
selection make their own traces. With the x86-64 archive alone, the lane's
install ended at its step `npm` on an AArch64 host, ahead of the first case, so
such a host gave no long run at all.

An archive of another architecture is refused by its name ahead of the first
fetch: `lane-read quint-archives` reads the words `linux-x64` and `linux-arm64`
in the URL. Without that read the archive unpacks and the lane ends at the
first start of `node` with the system's error for a wrong binary.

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
