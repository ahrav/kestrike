# Reuse the test executable's digest in cell launch fixtures

On 2027-01-01 we chose to hash the running test executable once per
process in `commands_tests::launch_data`. Each row of a binding test
creates a fresh fixture while holding the process's spawn guard.
Reading the same executable for each fixture made other tests wait.

Each call still hashes its workload. A new test executable starts with
an empty cache. The cell commands and the independent checks of the
image digest still read the executable themselves.
