`scripts/test-red-green.py` holds the check that every `plant.patch` under
`verification/plants/` applies to the checkout's files: its class
`StoredPlants` runs `git apply --check` on each, under the plant runner's
Git settings, and a second case shows the check refusing a patch whose
context a change rewrote. The plant runner keeps `does not apply` as a
result with exit 3 and gains no refusal, and no lane or job runs it.
Reason: a stored patch names lines of the planted file as context, and
nothing read the store when such a line changed: the runner is run by
hand, and its own self-test works on a fixture and reads no stored plant.
The plant `r12-standby-recheck` did not apply from the change that gave
`record_standby` its instance binding until its patch was made anew, and
its proof ran on no planted tree in between. The red-green self-test is
the one script check that already loads the plant runner and that CI's
`comment-policy` job runs on every pull request, on the request's merge
with `main`, so the change that rewrites a context line fails there and
makes the patch anew in the same pull request. A run of the runner in CI
would give the same verdict at the cost of two builds of the library's
tests and an archive for each plant.
