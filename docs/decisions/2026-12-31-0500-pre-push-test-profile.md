# 2026-12-31. Share the judges' build settings across Cargo tests of one tip

Use the [workspace profile](../agents/ci.md#pre-push-checks) for the
other Cargo test commands at a tip that selects the chaos judges.
Changing the profile between commands can make Cargo build the same
library tests twice in the shared directory. Keep each command, its
filters and its failure report separate. The base still builds in
isolation. Only the judges need to override the pusher's output settings
to compare the two reports.
