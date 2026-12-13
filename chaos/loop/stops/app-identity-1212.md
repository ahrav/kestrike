# Stop: the contract's identity texts and one fence probe do not describe runs made under the campaign's App

Runs of record of 12 December 2026 (`chaos/loop/stops/scenario-rows-1210.md`, "Answer on
the fence `ks-no-workflow-file-push`" and "The remake of 12 December 2026"). Request:
say under which identity later runs of this contract count, and approve the wording of
the frozen texts and the probe that follow from it. Point 6 of the answer of the
owner's delegate of 11 December 2026 at 23:18 UTC, recorded outside the repository and
relayed by the maintainers, sends these texts and the probe to a stop of their own.
This is that stop. It holds no run and waives nothing.

## The finding

The twelve runs whose ids end in `-1212b` were made by a session of a workstream on its
own worker, under that worker's AWS role and the campaign's GitHub App installation for
`ahrav/kestrike`. Five texts of the contract and one probe describe another identity.

**1. `trusted_base` names one identity.** `chaos/project.yaml` says that "one identity,
the Unix user tsw with the AWS role bsw-ct1-worker-host and the GitHub login of the
owner, runs the harness and the fence probes, writes the receipts and sets each
status". The probes of 12 December printed the same Unix user, another AWS role and the
App installation in place of the owner's login.

**2. Three fence rows attribute their refusals to that role.** `enforced_by` of
`ks-fleet-object-storage-is-unreachable`, `ks-fleet-compute-is-unreachable` and
`ks-no-new-paid-resource` in `chaos/ledger.json` each names the instance role
`bsw-ct1-worker-host`. Under the worker's role each of the three probes was refused on
12 December between 22:35:23 and 22:35:28 UTC, with exit 1. The facts those rows state
about the worker without a probe (the AWS profile it assumes, a configuration that
names no bucket or instance of a live fleet) were surveyed on the rehearsal's worker
and were read on no other.

**3. `ks-no-workflow-file-push` cannot be probed under the App.** Its `enforced_by`
says the token `gh` holds lacks the OAuth scope `workflow`. The probe reads the scope
list GitHub reports for the token. An installation token has none, so the probe exits 2
under every such token, a token that may write workflow files included. On 11 December
at 22:54 UTC it exited 2 on the worker, and the contract check printed
`probe-not-refused`. The delegate waived the exit-0 gate for that one fence and for the
runs of that remake alone. The runs went under a token minted with no `workflows` and
no `administration` permission, whose evidence is
`chaos/loop/stops/scenario-rows-1210-reduced-token.jsonl`. **The probe has not passed.**
The row's `enforced_by` also rests on two facts that the survey read once, on the
rehearsal's worker, and that no probe reads again: git pushes with the token `gh`
holds, through the credential helper that `enforced_by` names, and the home holds no
SSH key. Neither was read on the worker of these runs. The mint evidence records the
active credential of `gh` alone, so it bounds a push of a workflow file only where both
facts hold on that worker.

**4. The mint is unfenced reach.** The party that mints a token without the `workflows`
permission can mint one with it. No fence row and no probe bounds that party, and
`trusted_base` does not list it.

**5. The fence receipts in the tree are the rehearsal's.** The five receipts under
`chaos/receipts/fences/` record the Python probe's strings, so the contract check
prints `stale-probe` for each. The four receipts of 12 December are kept outside the
repository, because each holds the worker's role by name, in its identity line and,
for the three AWS fences, in `output` as well;
`chaos/loop/stops/scenario-rows-1210.md` records each by its SHA-256 and its verdict
and names the follow that commits new receipts that name no role in any field. While
the five lines stand, the validator renders no claim, whatever becomes of
`chaos/loop/stops/escape-pairs-1210.md`.

The runs this rests on: `upload-live-1212b`, `upload-corrupted-1212b`,
`cluster-live-1212b`, `cluster-stale-read-1212b`, `record-upload-1-1212b`,
`record-upload-2-1212b`, `record-cluster-1-1212b`, `record-cluster-2-1212b`,
`reach-live-1212b`, `reach-control-1212b`, `ordering-live-1212b` and
`ordering-premise-unmet-1212b`, with their 28 receipts under `chaos/receipts/`.
`chaos/loop/stops/2075-fix-record.md`, item 1, asks the same question for the fix of
#298 and has no answer in the tree.

## Options

1. **Later runs go back to the declared identity.** A session on the worker and under
   the role and login that `trusted_base` names probes the five fences, commits their
   receipts and makes the runs. No frozen text changes. The twelve runs of 12 December
   then stand as runs of another identity, and the owner says whether they count until
   that session has made its own. Undo: nothing to undo.
2. **The contract names the App and the workstream's worker.** At a freeze, by the route
   of an edit under `frozen_paths`: `trusted_base` names the identity that makes the
   runs and lists the mint as unfenced reach; `enforced_by` of the three AWS rows names
   the role that is refused; and the row `ks-no-workflow-file-push` gets a probe that
   can bound an installation token, such as a read of the token's permission names,
   beside a read of git's credential helper and of the home's SSH keys, with
   `enforced_by` worded for it. The five fences are then probed at the reviewed
   commit and their receipts committed, with the role's name in them, which needs the
   owner's word since the campaign keeps that name out of the repository today. The row
   changes make every receipt of record stale, so the runs are made again behind the
   freeze. Undo: restore the five texts, the probe and the earlier receipts and runs.
3. **Keep the texts and repeat the waiver for each remake.** Each later session asks
   for the waiver again, mints again and files its evidence beside its stop note. The
   five `stale-probe` lines stay, so no claim is rendered. Undo: nothing to undo.

## Recommendation

Option 2, at the next freeze, together with the texts that
`chaos/loop/stops/2075-fix-record.md` and `chaos/loop/stops/escape-pairs-1210.md` wait
on, so that one remake follows one change of the rows. Until then option 3 describes
what happens. The answer is the owner's, or that of the person a recorded owner
delegation names for it. Filing this stop passes no probe and lets no session make a
run or edit a frozen path.

## A change to the probe, by the freeze route: a fence receipt names no role and no instance

This section is a request of its own. The follow that the delegate's answer of
13 December 2026 names for the fence receipts wrote it
(`chaos/loop/stops/scenario-rows-1210.md`, "Answers of 13 December 2026 on the corrected
cause and on the fence receipts"). By
the answer of the owner's delegate, the side session, of 13 December 2026 at 04:50 UTC, recorded outside the repository,
the role that differs from `trusted_base` goes to this note "by the freeze route". The
maintainers relayed those words with the task of the session that wrote this section.
That session read the relayed words and not the record, and the owner did not write
them. The section answers none of the five items above and takes none of the three
options.

**The finding.** A fence receipt holds two fields that the probe writes:
`identity.output`, the identity line, and `output`, the answer of the fence's command.
The probe writes the role's name into both. The identity line reads `aws role` and the
name. The refusal line of each of the three AWS fences holds the caller's ARN, whose
form is `arn:aws:sts::<account>:assumed-role/<name>/<session>`, and `redact` of
`crates/kestrike-tools/src/chaos_harness/reach.rs` replaces the account number and each
unique id and keeps the name. So every receipt of a probe names the role of the worker
it ran on, and the four receipts of 12 December stayed outside the repository for that
reason (item 5 above). The refusal lines hold the worker's instance id as well, as the
session name of that ARN and as the resource of the stop probe.

**The change.** The probe writes the word `<role>` for the role's name: `aws role
<role>` in the identity line, and, in every line that `redact` reads, the run of
role-name characters behind each `assumed-role/`. It also writes `<instance>` for each
EC2 instance id in those lines, since an instance id names a host: the session name of
the caller's ARN and the resource of the stop probe's refusal. Every other byte of a
line stays. `identity` still exits 2 where it cannot read the caller as an assumed
role. The five probe strings, the ledger, `chaos/project.yaml` and the probe of
`ks-no-workflow-file-push` stay as they are. The change edits one frozen path,
`crates/kestrike-tools/src/chaos_harness/`, in `reach.rs` and in its cases
`reach_tests.rs`. The description of the pull request that carries it names the exact
diff over the frozen paths by its line count and its SHA-256.

**What it rests on and what it makes stale.** It rests on no run. The probe's source is
a file that each chaos tool's build digest hashes, so on a tree that holds the change
the 28 receipts of these twelve runs read `stale-receipt`: `upload-live-1212b`,
`upload-corrupted-1212b`, `cluster-live-1212b`, `cluster-stale-read-1212b`,
`record-upload-1-1212b`, `record-upload-2-1212b`, `record-cluster-1-1212b`,
`record-cluster-2-1212b`, `reach-live-1212b`, `reach-control-1212b`,
`ordering-live-1212b` and `ordering-premise-unmet-1212b`. Read once on an aarch64 Linux
worker, on `main` `230d2deed61999a8f197038bc78f7dece87f7324` with the change applied and
nothing else: the contract check exits 1 with 44 lines, the 8 that `main` prints and 36
more (28 `stale-receipt`, and `witness-missing` and `control-missing` for each of the
four other invariants); the receipt replay exits 1 with 28 lines, and each names
`key.judge` alone as the field that differs. By "When the receipts of record are made
again" of `docs/agents/chaos.md`, this section is that change's stop note. It stands in
a commit of its own ahead of the commit that holds the change, and the answer names the
pairs a session may retire.

**The route.** An edit under `frozen_paths` waits for a sitting of three judges, of two
model families or more, that approves its exact diff by name. The lead of the ticket
then marks the pull request ready and the driver merges it by hand
(`chaos/approval-policy.md`, "Stops for the owner"; `docs/DECISIONS.md`, "Guidance", the
entry of 2026-12-10). The full commit id of that merge is the next freeze. No probe
runs from the changed tree before the sitting has approved: "Validate the contract" of
the guide holds a changed file under `crates/kestrike-tools/` to a review of that exact
revision before the probe script runs.

**Options.**

1. **The change lands, four fences are probed again and the twelve runs are made
   again.** The sitting approves the diff. The four fences that the delegate's answer of
   04:50 UTC names, `ks-fleet-object-storage-is-unreachable`,
   `ks-fleet-compute-is-unreachable`, `ks-no-new-paid-resource` and
   `ks-run-keeps-earlier-runs`, are probed from the reviewed tree under the reduced
   token, and their receipts, which name no role and no instance, are committed as new
   receipts. The twelve runs are made again behind the change under new run ids, on
   one archive at the branch's head, and the twelve pairs above leave the tree in the
   commit that adds their replacements. This is a third make of those runs. Four of the
   five `stale-probe` lines clear and one stays: the probe of
   `ks-no-workflow-file-push` exits 2 under every installation token (item 3 above), so
   its receipt stays the one the tree holds until that fence has an amended probe.
   Undo: revert the commit of the change, which brings the role's name and the
   instance id back into the probe's lines and makes every receipt written under the
   changed build stale in turn, and restore the retired pairs from the commit before
   their removal.
2. **The probe stays as it is and the receipts name the role.** The receipts of a new
   probe are committed with the name in both fields, which needs the owner's word, as
   option 2 of this note's first part says. No receipt goes stale. Undo: remove those
   receipts.
3. **Nothing changes.** The four receipts of 12 December stay outside the repository,
   the five `stale-probe` lines stay, and the fence record of the twelve runs stays
   unverified from the repository. Undo: nothing to undo.

**Recommendation.** Option 1. It gives what the delegate's answer of 04:50 UTC asks of
the follow, receipts that name no role in any field, keeps the worker's instance id out
of them as well, and changes no word of the contract's identity texts. Its cost is one
more make of the twelve runs. The diff is the
sitting's to approve, and the twelve pairs are the owner's to name for retirement, or
the named delegate's. Filing this section passes no probe, retires no pair and lets no
session edit a frozen path.

**The answer.** The request has its answer:
the answer of the owner's delegate, the side session, of 13 December 2026 at 12:24 UTC, recorded outside the repository,
which is yes: "The delegate names the twelve `-1212b` pairs, by the run ids the stop
note lists, for retirement and one make behind the probe change." The retirement and
the one make are those of option 1 above. A lead of the campaign relayed the answer's
text, as copied from the record, to the helper session of #1613 that wrote these lines.
That session read the relayed text and not the record, and the owner did not write it.
The answer says of itself: "It was read first by a second reader on the other model
family: it holds only with its changes, and all eight are taken." Its ten terms follow
word for word; a bracket stands where the answer names a record or a session of the
campaign:

> (1) Scope. The twelve pairs and no other; the three `ks-escape-2075` pairs stay
> retired. A pair is retired only where its receipt reads `stale-receipt` from either
> change of term (3). If another run of record reaches `main` before the probe change,
> the question returns to the delegate.
>
> (2) Order. The stop note's commit is pushed alone, from a tip whose findings are
> those `main`'s tip prints, and cites this answer. The probe change lands behind it.
> The patch's second commit was made 81 seconds behind its first and ahead of any
> answer; it is accepted by its id as the change, since it has reached no record.
>
> (3) One make behind the later landing. No probe and no run starts before the later
> of the probe change and the `tool.sh` change (#2424) is on `main`, and the note names
> #2424's change before it lands. The remake guard stands from the first of the two
> landings to the make's merge. If #2424 is closed, one make stands behind the probe
> change and nothing more is owed on its account.
>
> (4) The probe change lands as its own freeze merge by the driver's hand. The push of
> the make by [a question of the campaign]'s form carries no frozen path. [A lead]'s
> default of one branch for the patch and the runs is refused.
>
> (5) Verdict carry and attempts. Each remade receipt's verdict equals the retired
> one's, shown in a verdict table; the first valid run of each is kept, every attempt
> is logged, and no row's status changes. A remade receipt that reads another verdict
> or `incomplete` stops the make for that pair, which stays in the tree with its own
> stop.
>
> (6) Evidence kept. The retired runs' evidence digests go in the finding file, and the
> record names the commit that keeps the retired pairs.
>
> (7) The fences. The four fences of the answer of 04:50 are probed again from the
> reviewed tree under the reduced token (no `workflows`, no `administration`, one
> repository) and refused, and their role-free, instance-free receipts are committed
> before the first run. The fence `ks-no-workflow-file-push` keeps its receipt with its
> `stale-probe` line and reads "waived, probe not passed" for these runs, for good; the
> waiver names both of the guide's gates (exit 0, and no finding on a fence) and covers
> this make's runs alone. The token's terms, the mint evidence, the pinned tree and the
> mint route named as unfenced reach bind as in the answers of 11 December at 23:18 and
> 13 December at 08:28.
>
> (8) What the record may claim. For the four fences: refusals verified, identity not.
> The log states that the probes and the runs used one worker, by a locator and no host
> name, and that the probing role differs from `trusted_base`. The stop note's items 1
> to 5 stay open, and `main`'s chaos claim stays unrendered for this run.
>
> (9) At the landing: the validator names no finding that `main`'s tip lacks and no
> `stale-receipt` on a remade pair, read on the commit that merges or with the tip
> recorded as unmoved; every evidence file hashes to its receipt.
>
> (10) On a failure of term (2), (5) or (9) the make stops and the question returns to
> the delegate; nothing is retired on a partial make.

**The terms read against this note.** "The stop note" of the terms is this file. "The
run ids the stop note lists" are the twelve under "What it rests on and what it makes
stale" above, and "the stop note's items 1 to 5" are the five items of "The finding" in
this note's first part. The answer closes none of them and takes none of that part's
three options.

Term (2). The commit that holds these lines cites the answer. With the commit ahead of
it, which holds this section's first text, it is the whole push: two commits of text
under `chaos/loop/` and nothing else. "The patch" is the pair of commits that a session
of #1613 made on 13 December 2026, ahead of the answer: the first at 08:54:16 UTC, with
this section's text as far as "Recommendation", and the second at 08:55:37 UTC, the
change. The id the answer accepts is that second commit's,
`44da9369185be610fcd18c78d340d5d9ed06d3f4`. No branch of this repository held it at a
fetch of 13 December 2026 at 12:56 UTC. Read once on an aarch64 Linux worker: the two
commits, applied to `main` `230d2deed61999a8f197038bc78f7dece87f7324` with their
author's name and dates as the committer's, have the ids `3b6d22b18e29` and
`44da9369185b`, and the second commit's diff over the entries of `frozen_paths` is 319
lines with the SHA-256
`7952b48b1c9b0c1c39cd225f2bf9a9ad088e6fc34f6b00ac05929e9f89757f97`, in two files,
`reach.rs` and `reach_tests.rs` of `crates/kestrike-tools/src/chaos_harness/`. This
note records no vote of a sitting; that record belongs to the pull request that carries
the change.

Term (3) and the change of #2424. #2424 is an issue of this repository, "Lanes:
unchecked build inputs reach the Quint replay, and the Kani and GenMC lanes publish
Cargo configuration that can hold a credential", closed on 13 December 2026 at 02:31 UTC,
ahead of the answer of 12:24 UTC. That closing is not the closing that the term's last
sentence names, "If #2424 is closed". The terms do not say so. The follow's owner, the
lead of #1613, does, in a reading of 13 December 2026 at 13:37 UTC that is recorded
outside the repository and was given to the session that wrote these lines: "#2424" in
the term is the change that its first sentence names, "the `tool.sh` change (#2424)",
and "closed" means that change set aside without landing under a ruling of the
maintainers. No file of this repository holds such a ruling. So the issue's closing
starts no probe and no run. The change
the term names is a change to the launcher, `scripts/tool.sh`, whose first commits say that
they are part of #2424. By its own decision texts the launcher prints a fixed line in
place of a failed build's output that ends in the shape of Cargo's message for a
configuration it could not load, reads a toolchain pin as ASCII graphic bytes in the C
locale, and builds the tools crate in a shell that `env -i` starts with a fixed list of
environment names, ending with status 126 where it cannot start that shell. Read once
on 13 December 2026 at 12:56 UTC: the change stood on a branch of this repository at
`e8163b21ed27da6421261c39035b6f3871b50d5e`, 18 commits that `main` lacks, with no pull
request, so it can still change before it lands. `scripts/tool.sh` is an entry of
`frozen_paths`, so the change lands by the freeze route, and it is a file that each
chaos tool's build digest holds whole (`docs/agents/tools.md`, "What a port keeps").
Read once on an aarch64 Linux worker, on `main`
`f00bd976ce8293d9ace9d958609614f3af220ac1` with `scripts/tool.sh` of the change's
commit `e8163b21ed27` in place of `main`'s and nothing else changed: the contract check
exits 1 with 44 lines,
the 8 that `main` prints and 36 more (28 `stale-receipt`, and `witness-missing` and
`control-missing` for each of the four other invariants), and the receipt replay exits
1 with 28 lines, each of which names `key.judge` alone. Those are the counts this
section gives for the probe change. So whichever of the two changes lands first makes
the 28 receipts stale, no probe and no run starts until both are on `main` or the
launcher's change is set aside without landing, and one make follows. The term's remake
guard is the campaign's, and
no file of this repository states it.

Term (4). The probe change has a pull request of its own, and its merge is the freeze.
The runs and their receipts go in another push, which changes no frozen path.

Term (7). "The answer of 04:50" is the delegate's answer of 13 December 2026 at 04:50
UTC, which `chaos/loop/stops/scenario-rows-1210.md` holds under "Answers of 13 December
2026 on the corrected cause and on the fence receipts", and its four fences are the
four that option 1 above names. That section gives the follow's receipts a due time,
within 24 hours of the landing of the pull request that holds it, which is #2499,
merged into `main` on 13 December 2026 at 07:12 UTC. By the word of the follow's owner
of 13:37 UTC that the paragraph on term (3) cites, the lead of #1613 sets that due time:
the answer of 04:50 UTC asked for a named owner and minute, and the lead of #1613 named
them. Terms (3) and (7) put the same receipts behind the later of two landings, and none
of the ten terms names a due time. So the lead of #1613 replaced it in that word: the
receipts are due within 24 hours of the later of two events, the probe change's landing
and the launcher change's landing or its being set aside. No probe starts ahead of that
later event to meet a due time. The same note holds the answer of 11 December 2026 at
23:18 UTC under "Answer on the fence `ks-no-workflow-file-push`". No file of this
repository holds an answer of 13 December at 08:28. The words stay above because the
terms are quoted whole, and the session that probes the fences reads that answer's
terms from the record outside the repository.

**No other run of record stands to go stale.** An earlier follow of #1613 was to make
two runs for a witness of `ks-no-fill-admitted-after-close`. The answer says that they
"would go stale unnamed if they ever land ahead of the change" and asks this note to
say that they are unmade. They were never made, as a lead of the campaign relayed with
the answer. The tree agrees: it holds no run of `ks-escape-2075` and no receipt of that
invariant, the contract check prints `witness-missing` and `control-missing` for it,
and `chaos/runs/` and `chaos/receipts/` hold the twelve pairs and, beside them, the
fence receipts alone. So no run of record outside the twelve pairs stands to go stale
behind either change. By term (1), a run of record that reaches `main` ahead of the
probe change returns the question to the delegate.

**What the commit that holds these lines changes.** Text alone, in this note and in
`chaos/loop/log.md`. It retires no pair, passes no probe, makes no run and edits no
frozen path. The twelve pairs leave the tree in the commit that adds their
replacements, under the terms above.
