# Build simulations from the last verified batch

From 31 December 2026, build simulations from `verified`. The build
lead checks the full gate record before advancing this branch. The
publisher can follow that decision even when `main` has moved ahead.
For the publisher alone, this replaces the reader's record check
in [the verified branch rule](../agents/ci.md#the-verified-branch)
of 31 December. The worker's records live outside the checkout.
The publisher needs only the branch to select the checked commit.
An incorrect branch update can therefore select the wrong build.
The publisher fetches the remote branch into an explicit tracking ref
and resolves that commit before it reads or stores a build. A failed
fetch leaves the current build in place. Install the new binary on
the publisher to change the branch it follows. The rules for landing
on `main` stay in [Landing](../DECISIONS.md#landing).
