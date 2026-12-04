`verification/artifact-maps.json` holds `scripts/fold-decisions.py` under
`tools`, as the kind `decision fold check` with an empty `judges`, and its
self-test is `scripts/test-agent-hooks.py`, which the map holds as a tool
self-test. The map's case in that file refuses a map whose `tools` no longer
match the fold. Reason: the entry of 2026-12-03 17:55 names a tool by the
formal artifact its verdict decides, and the fold decides the decision record,
which is none, so the map's reader passed over a change to it. A landing's
gate runs the fold through that self-test, so the fold is a gate's command,
and a change to a gate's command owes its self-test's run like a change to a
judge. Its `judges` is empty by the entry of 2026-12-03 21:00: its commands
decide no kind of `maps` or `records`. The push hook starts its `--base`
alone and the workflow reaches it only through that self-test, and it has no
kind to hand on, so `ARTIFACT_MAP_STARTS` takes no row.
