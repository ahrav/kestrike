`scripts/bind-holders.sh` exits 2, ahead of every read of sysfs, unless
`id -u` prints 0, `readlink /proc/self/ns/pid` reads `pid:[4026531836]`,
`readlink /proc/self/ns/user` reads `user:[4026531837]` and the `CapEff`
of `/proc/self/status` holds `CAP_SYS_PTRACE`, and exits 2 ahead of its
headings where the device numbers it read are fewer than the names it
looks for. A change of the script revises
`docs/runbooks/failover/RB-bind-volume.md` and raises its revision in
the same change, by a rule in `AGENTS.md` and in the runbooks' README.
Reason: a caller refuses a bind on the read's status, and a status 0
must rest on a read of every process of the host and of every device
number of the namespace. In another PID namespace the kernel lists that
namespace's processes alone, and on a `/proc` mounted to hide processes
it lists no entry for a process the caller may not trace, which another
user than root, a user of another user namespace and a root without
`CAP_SYS_PTRACE` may not; a holder that is not listed gives no error; a
node whose `dev` could not be read was looked for by name alone, and a
descriptor on it printed no line. The two numbers are the inodes
`kestrike-bind` compares and the capability is the one it tests
(`in_initial_pid_namespace` in `bind/host.rs`, `traces_every_process` in
`bind/walk.rs`), so the read and the tool refuse the same views. The
script takes no input for the reads of its access, for the reason it
takes no root: an input that answered them would be a way around the
refusal. The self-test answers `id` by a shell function ahead of the
text it runs and has the script read a directory of the test's in place
of `/proc/self`. The rule on the runbook stands in prose because
`readiness.py check` anchors Rust and Python sources alone, as it does
for the reconciler's unit file; a digest of a cited shell script in
`check` would be a new kind of anchor and is not part of this change.
What the script still does not close is what its scans cannot see at
their moment, which its header and step 2 of the runbook list; for one
of them, a ring that is submitting and prints its count alone,
`kestrike-bind` reads the listing again up to 8 times and binds
nothing where it stays short.
