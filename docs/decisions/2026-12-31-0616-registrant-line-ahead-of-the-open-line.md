# 2026-12-31. An accepted open writes a registrant line of its own tag directly ahead of its open line

Where the tenure's sequence ran over a fencer, an accepted open offers
its writer one more line, whole and directly ahead of the open's line
(`REGISTRANT` in `crates/kestrike/src/host/incarnation.rs`):

```text
registrant volume=<id> incarnation=<n> local=<d> own=<d> holder=<d>
```

Each `<d>` is the SHA-256 digest of a registrant pair, or `none`: the
local record's pair, the host's own pair as the last Report of the open's
sequence listed it, and the pair that Report named as the holder. The
owner's supervisor keeps the newest such line in
`<state directory>/registrant`.

Reason: a record of two owner hosts needs each owner's registrant beside
the store both read, without a host identifier or a key in a record. The
line's own tag keeps every count of opens by the open line's tag, and its
place ahead of the open's line keeps that line directly ahead of the call
that tells the caller of the open.

This replaces no decision.
