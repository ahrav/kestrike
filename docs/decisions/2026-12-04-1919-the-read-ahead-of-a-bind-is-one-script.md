The read ahead of a bind of a volume is one command,
`scripts/bind-holders.sh`: step 2 of
`docs/runbooks/failover/RB-bind-volume.md` names it and no longer
carries its scans, it reads the host's own `/proc` and `/sys` and takes
no other root, and its cases stand in `scripts/test-readiness.py`. The
hardware lane starts no bind, so the test files that have an operator
bind a volume name the script ahead of `kestrike-bind`, and a sweep
says in its first line that the bind and its read are the operator's
and that the lane checks neither. `scripts/guest-binder.py` does not
call the script. Reason: a caller can refuse a bind on an exit status
and cannot on a block of a runbook, and two copies of the scans would
drift. An option or a variable that pointed the read at another tree
could turn a read for a bind away from the host, so the self-test
rewrites the two paths in the text it runs instead. The cases stand in
a self-test the workflow already runs, since a self-test file of their
own runs nowhere until a workflow names it. A sweep reads mappings
files that a bind wrote ahead of it, and once a controller is on
`vfio-pci` the kernel has no namespace left to read, so the lane can
state the duty and cannot check it. The guest harness binds through a
library test inside a guest whose initrd the repository does not build,
on a backing file the harness creates for that run and removes after
it, and that test opens a partition of the namespace itself to see the
bind refuse: a read there has no holder's writes to guard and would
print the test's own holder. The debt it leaves: an operator on a host
with no checkout has the runbook's description of the read and not its
commands, the tool's help text still sends no operator to the read,
and the registry's copies of the ignore reasons were made by one
substitution over the source attributes and the registry, since the
repository holds no generator of the registry.
