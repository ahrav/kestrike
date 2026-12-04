The record of the portable sanitized SPDK install,
`crates/spdk-sys/src/generated/installs/x86_64-unknown-linux-gnu-x86-64-v2-asan`,
is committed with its target line, header digest and output and without
the lineage that `crates/spdk-sys/native/install.sh record` wrote behind
them on the host that built the install. The record of the native
sanitized install stays beside it, and `scripts/rust-lane.sh asan`
refuses a host other than x86-64. Reason: a lineage names the compiler,
the build inputs and the sha256 of every archive of one build, and the
build script and the lane's `native_identity` refuse an install that
measures otherwise, so a record with a lineage serves the one install it
was written from. A runner whose own build of the pinned commits
measures another compiler or another archive would fail on it, as a
native install fails on the header digest today, and the stub installs
of `scripts/test-rust-lane.py`, which select the committed records by
their flags, could not select the record the sanitized lane's tests now
read: run against that stub, the record with its lineage ended at
`records a lineage this install does not measure`. The five records
before it carry no lineage. The three lines are the bytes
`crates/spdk-sys/regenerate.sh` wrote, and `install.sh record` writes
the lineage again on a host that holds the install. The cost is that the
build and the lane check the headers and the generator of a portable
sanitized install and not its archives, as for every other record.
Whether two controlled builds of the pinned commits on equal hosts yield
equal archives was not measured. The native record stays because no
test forces it out, `scripts/test-verify-receipts.py` reads it as a
committed record, and it serves the host whose `-march=native` headers
it digests. The lane's refusal follows the ThreadSanitizer, litmus and
barrier steps, which name the one architecture they run on: the lane
builds for `x86_64-unknown-linux-gnu`, and both sanitized records are of
x86-64 installs.
