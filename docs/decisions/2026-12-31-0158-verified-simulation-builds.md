# Build simulations from the last verified batch

From 31 December 2026, build simulations from `verified`. The build
lead checks the full gate record before advancing this branch. The
publisher can follow that decision even when `main` has moved ahead.
The publisher relies on [the build lead's check](../agents/ci.md#the-verified-branch).
The worker's records live outside the checkout. The publisher pins
the branch tip for a pass without reading the records itself.
An incorrect branch update can therefore select the wrong build.
The publisher fetches the remote branch into an explicit tracking ref
and resolves that commit before it reads or stores a build. The
publisher refuses a rewind so the operator can check the corrected
tip's full record before restoring the tracking ref. Fetch without
`--quiet` so the failed pass records why Git rejected the update.
A failed fetch leaves the current build in place. After a repair,
check each runner's build because a restart can resume the old one.
Install the new binary on
the publisher to change the branch it follows. The rules for landing
on `main` stay in [Landing](../DECISIONS.md#landing).
