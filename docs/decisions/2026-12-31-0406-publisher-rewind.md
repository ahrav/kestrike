# Recover a simulation publisher after a rewind

On 31 December 2026 we extended the [verified build decision](2026-12-31-0158-verified-simulation-builds.md).
The publisher refuses a rewind so the operator can check the corrected
tip's full record before updating the tracking ref. A quiet fetch can
hide the rejection. A later Git maintenance notice can also displace
it from the last line of the error. Fetch without `--quiet` and keep
the first Git error, fatal message or rejected ref in the failed
pass's reason. A later maintenance failure can otherwise hide a lock
that prevents the publisher from updating the tracking ref.

The operator fetches the checked commit by its full ID before updating
the tracking ref because the checkout may lack that object. Each runner
can resume an older copy after a restart. Check its build in a fresh
health record before counting its results for the corrected build.
