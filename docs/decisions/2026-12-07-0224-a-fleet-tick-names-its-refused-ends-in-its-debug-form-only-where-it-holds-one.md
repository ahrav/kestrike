A tick of the fleet's model (`degraded::Tick` under
`crates/kestrike/src/net/takeover_history_tests/fleet/`) holds the `End`s
its plan refused in a field of its own, `refused`, and its `Debug` form names
that field only where the tick holds one. A report's closing line hashes the
report's `Debug` form (`Report::lines`), so under the derived form the field
moves the line of every run that logs a tick: on root 1 the catalog's digests
of `plane-outage`, `store-outage`, `store-latency`, `enroll-outage` and
`cycles` move, and the ten pinned digests, whose runs log no tick, stand.
Under the hand-written form each of the catalog's root 1 digests and each
pinned digest reads as on the tree without the field, so the identity tag
(`IDENTITY_TAG`) stays. Reason: `Config::identity` takes a new tag for a
change that moves a line of a run with no plant armed, and a recording made
ahead of such a change is refused as stale. No run of the catalog or of the
pins on root 1 logs a refused `End`, since every entry the fleet seeds binds
its member's instance, so a tick with none holds no fact its form without
the field lacked; two ticks that differ in the field still print two forms,
and a run that does log a refused `End` prints it under its own name. A
recording made ahead of this change whose run logs a refused `End` holds
that `End` among its tick's steps, so under the unchanged tag it reads a
digest mismatch on this tree and is recorded again.
