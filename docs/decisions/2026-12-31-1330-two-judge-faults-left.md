# 2026-12-31. Two faults of the tools that judge are left as they are: a lock taken by its path's name in the io2 measuring case, and a version line that the pinned formal build misreads

**The measuring case of the kind io2 takes its owner lock by the state
path's name, ahead of its comparison with the admitted directory.** The
tenure is still refused, so no measure of the kind runs over the other
directory. Ahead of the comparison the kind's steps can have lifted a stop
mark that stands in the other directory and started the environment, which
the refusal then ends. The fault needs a writer that replaces the directory
at the state path between the admission and the tenure of one measure. The
two other tenures compare first.

It is left because its cure changes `io2/stand.rs`, which calls
`Steps::bound` of `cell/measure.rs`, or the signature of that function,
which `io2/admission.rs` implements. Both files of `io2` are sealed inputs
of the kind. A measured run counts only
where every sealed input reads equal between its commit and the tip, so
the change would take the count from every run under the present seal.
The cure is owed at the kind's next seal, whatever the reason of that
seal.

**The Kani adapter of the pinned `formal` build takes each line of a
check's output that opens with `CBMC` and a digit as a report of the
solver's version.** A line of an assertion's or a cover's description
that opens that way is compared with the solver pin of
`formal/project.yaml`. A passing check can so end at exit 2 with
`version drift`. The fault never marks a failing check as held, so no
property is wrongly recorded as held. The hosted Kani lane does not have
it, since that lane reads the run's header alone.

It is left because the adapter's source stands outside this repository,
which pins the build by its digest under `judge_builds`. No change here
repairs it, and nobody searched whether its source can be reached. The decision ends where a repaired build is offered, or
where a target of the formal ledger is to run on Kani. The repaired
build then enters with its own digest, behind a test that replays two
runs with the pin present: one with matching banners and a description
line that opens `CBMC 6.10.0`, which is held, and the same run with its
real banner at 6.10.0, which is refused.

Reason: a correctness gap that is not fixed stands documented with its
consequence. Neither fault lets a wrong result through: the first ends
in a refused tenure, the second in a refused check.
