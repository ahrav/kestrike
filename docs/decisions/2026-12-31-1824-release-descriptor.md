# 2026-12-31. A release of default builds has one stored descriptor, written by a tool and printed by the inspector

A release of default builds gets one stored file that a person reads at
step 11 of `docs/runbooks/failover/RB-activation.md`: the release's id,
its target and its whole list, one entry for each digest with every
ground for which the entry stands. The tool
`bash scripts/tool.sh release-descriptor write` writes it, and
`kestrike-inspect formats release FILE [--listed]` prints it. Reason:
step 11 asks for an id, a target and a whole list, `Release` of
`crates/kestrike/src/failover/rollout/gate.rs` is a value in memory,
`build-record write` names a build's outputs and no entry of a release,
and `kestrike-inspect formats listed` reads loose sets, so a person who
took the step had no file to read the list from and no command that
held one to its build record.

The sentence of `docs/agents/deploy-controller.md` that this tree holds
no file form of a release stands for the form that a person hands the
controller, which the controller's contract defines. The descriptor is
no such form: no built part makes a `Release`, a `Command`, an
`Authorization` or an `Order` from it, and that guide says so beside
its sentence.

The choices, each with its reason:

1. **Which entry of step 11.** The descriptor serves the activation
   change's entry. The five further shard lines of that entry are
   deployment evidence and no member of the form; the open-gate entry
   omits them, and an install names no release. Reason: the form holds
   what a release is, and the shard lines are what a deployment showed.
2. **A value with no source.** The id comes from the build's record or
   the deployment's records, and where neither states one, nothing is
   written. The target and the whole list are required. The
   configuration digest, the policy number and the color order are
   written with their source or, where no record states them, as their
   key and `source=none` with no value. Reason: a defaulted member
   would read as a statement of the deployment. A directory's colors
   give no order, so the color order is the record's, unsorted.
3. **One build of one revision on one deployment that serves no
   customer.** The tool takes one build record and refuses a deployment
   record of another revision or one that does not state
   `customers=none`. Reason: the descriptor says of itself that it was
   written for such a deployment, and every digest and set of it comes
   through the one record.
4. **What the list holds.** Exactly the target, each digest a listed
   host reports, a report its record calls stale among them, and each
   digest a listed host can start, one entry a digest with every ground.
   A digest that stands in a host's history alone has no entry, and an
   output has none for printing a set. Reason: these are the digests a
   zone host may still report, which step 11 names; a longer list would
   claim comparisons the step does not owe, and a shorter one would
   leave a build a host can run unlisted.
5. **Where a set comes from.** From the build record alone: the print
   that the record binds to the entry's digest, inline in the record.
   The default owner prints no set, so its entry holds the print of the
   build's `kestrike-inspect` and names that file's digest beside its
   own. No typed set, checkout, revision table or deployment capture
   supplies a row. The ruling also allowed a capture named and verified
   by its SHA-256; the record's form names none, so that road is not
   built. Reason: the build record is the one file that binds a digest
   to the build whose program printed a set.
6. **Laid bytes.** The tool computes the SHA-256 of each laid file and
   holds it to the record's output of the file's last name. The target
   stands only behind a laid `kestrike-owner`, and a digest a host can
   start only behind a laid file of that host. A reported digest needs
   none. Reason: a report can outlive its file, and a digest that a
   record lists as startable is a claim until bytes show it.
7. **Three cases leave no descriptor.** A required entry that is
   missing, a digest with no set bound by the record, and two sets of
   one digest; every other refusal leaves none either. A digest with no
   bound set returns the question to the ruling that allowed the
   descriptor. Reason: a partial list read as a whole list is the fault
   the step exists to catch. Two sets of one digest are refused
   whatever their rows, as `kestrike-inspect formats built` refuses that
   record whole.
8. **The reader's two forms.** Without a flag the word prints the file
   whole; with `--listed` it prints the sets of the entries alone, the
   text that `formats listed` and `formats compare` take. The grammar of
   `formats listed` does not change. Both forms read the file whole
   first and refuse a file that is no whole descriptor, one cut behind
   a whole entry and a loose file of sets among them. Reason: the cases
   and the word table of `formats listed` pin its grammar, and a prefix
   printed ahead of a refused tail would read as a list.
9. **A list that holds the owner alone.** The tool writes it as it is
   and pads nothing. Reason: the comparison needs one grounded file
   that prints for itself, and an entry added to get one would list a
   digest no host grounds. Such a list is no pass of the exercise.
10. **Where the two programs stand.** The writer is a tool of
    `crates/kestrike-tools`, beside the build record's writer; the
    reader is a word of `kestrike-inspect`, beside `formats built`. The
    form is held twice over the fixture
    `crates/kestrike/tests/support/release_descriptor/descriptor`, as the
    build record's is. Reason: the tools crate does not depend on the
    kernel crate, and the inspector is the program a person has on a
    host.
11. **What the descriptor says of itself.** Five sentences stand in
    every descriptor, behind its count of entries: the target runs no
    owner and the owner's declared format set is unread; the default
    file only refuses and reads and writes no sealed root; the
    descriptor was written from the build's record, for a deployment
    that serves no customer, by the people who took the step, and no
    release pipeline and no controller wrote it; no gate took it and it
    shows nothing of a send; and it is not the release a gate-opening
    change would roll out, for which step 11 is taken again whole, with
    its own comparison record. Reason: the file is read apart from the
    step that made it.

What this does not decide or show. No descriptor of a real release is
committed, and no run of the tool or of the word on a deployment is
recorded, so every mark of the runbook stands and its Status stays
`DRAFT`. The descriptor holds no signature. Neither program uses a
gate, a controller, a store, a pipeline, a lock or a device, and the
stored form is no part of the controller's interchange. The cases use
the digests of scripts that stand in for outputs.
