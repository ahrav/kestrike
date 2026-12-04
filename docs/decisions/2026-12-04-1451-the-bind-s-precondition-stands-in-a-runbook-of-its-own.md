The precondition of a bind of a volume, that no process holds the
volume's namespace open, stands in a runbook of the bind itself,
`docs/runbooks/failover/RB-bind-volume.md`, with the read that shows it
and what a miss costs. Reason: the bind's in-use check can answer while
a process holds the namespace, and no runbook, guide or game day named
the bind. The tool's help text names it and is production code, which
this change leaves as it is. The other place weighed, a prerequisite in
the step of `RB-host-replacement.md` or `RB-zone-return.md` that adds or
starts a host, is met ahead of two kinds of bind only, in procedures
that end where a host's own setup begins, and the operators who run the
tool on this tree, those of the hardware lane and of the host pair, open
neither. The runbook lies with the failover runbooks because the
readiness check reads that one directory and its index. The debt it
leaves: the tool's help text sends no operator to the runbook.
