The address-sanitized lane (`scripts/rust-lane.sh asan`) exports
`ASAN_OPTIONS=detect_leaks=0:allocator_may_return_null=1`, builds its two
targets on two Cargo jobs of its own (`ASAN_BUILD_JOBS`, which each build
step names as `--jobs` on every host), and takes its deadlines from a
measurement at that count: 63 minutes for each build step, 119 for the
run and two for each listing, 249 in sum, so the workflow's step needs
254 and its job 274 or more. `verification/asan/measurement.json` holds that
measurement, of 4 December 2026 on an x86-64 host against the portable
sanitized install, with the job count as its field `build_jobs`, which
the lane's self-test holds equal to the lane's. Reason: on its first
run to its tests the lane failed in two ways that no code under test
caused. The sanitizer's allocator ended the library's test process at a
reservation the test requires the allocator to refuse; under
`allocator_may_return_null=1`, which the ThreadSanitizer step already
sets, it returns null as the system allocator does and the test passes.
On the four jobs the workflow gives every job, the process tree of the
first build step peaked at 13,066 MiB, above a runner's 12,288 MiB; on
two it peaked at 11,377 MiB and the second step at 10,715 MiB. The count
is the lane's and holds on every host, not one chosen by a host's
memory: the peak and the deadlines rest on one measurement at one count,
and a count per host would be a second path that needs a record of its
own and that no run on a larger runner would exercise. The count stands
on the command line of the two steps that compile, where it shows in
each step's command and outranks `CARGO_BUILD_JOBS`; the listings and
the run compile nothing. The minutes are the least the lane's rule
admits, four times the longer build step's 931 s and ten times the run's
713 s, each rounded up; the rule's factors serve the guest lane too and
stay. The cost is time: a pass of the measured shape takes about 39
minutes where the record of 16 October read four, and a build or a run
that hangs now holds its runner until 63 or 119 minutes pass. The margin
under the runner's memory is 911 MiB, and one job was not measured. The
measured run ended with status 101 on six of the library's tests, which
failed on premises of the host and printed no sanitizer report; the
record's caveats say so, and its figures are of a run that executed
every test. The hardware cases of `native::chain_tests::real` assert the
lane's options in their child word for word and follow the new value;
they were not run, since they need root, hugepages and a VFIO device
under the sanitized install.
