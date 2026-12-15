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
several-extent-fill-promised and has no answer in the tree.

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
text, as copied from the record, to the helper session of cells-start-scan-parses that wrote these lines.
That session read the relayed text and not the record, and the owner did not write it.
The answer says of itself: "It was read first by a second reader on the other model
family: it holds only with its changes, and all eight are taken." Its ten terms follow
word for word; a bracket stands where the answer names a record or a session of the
campaign, and a bracket that holds the name of a piece of work stands where the answer
gives that work's tracker number:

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
> of the probe change and the `tool.sh` change ([lanes-unchecked-build-inputs]) is on `main`, and the note names
> [lanes-unchecked-build-inputs]'s change before it lands. The remake guard stands from the first of the two
> landings to the make's merge. If [lanes-unchecked-build-inputs] is closed, one make stands behind the probe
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
of cells-start-scan-parses made on 13 December 2026, ahead of the answer: the first at 08:54:16 UTC, with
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

Term (3) and the change of lanes-unchecked-build-inputs. That name is the name of an issue of this repository, "Lanes:
unchecked build inputs reach the Quint replay, and the Kani and GenMC lanes publish
Cargo configuration that can hold a credential", closed on 13 December 2026 at 02:31 UTC,
ahead of the answer of 12:24 UTC. That closing is not the closing that the term's last
sentence names, "If [lanes-unchecked-build-inputs] is closed". The terms do not say so. The follow's owner, the
lead of cells-start-scan-parses, does, in a reading of 13 December 2026 at 13:37 UTC that is recorded
outside the repository and was given to the session that wrote these lines: "[lanes-unchecked-build-inputs]" in
the term is the change that its first sentence names, "the `tool.sh` change ([lanes-unchecked-build-inputs])",
and "closed" means that change set aside without landing under a ruling of the
maintainers. No file of this repository holds such a ruling. So the issue's closing
starts no probe and no run. The change
the term names is a change to the launcher, `scripts/tool.sh`, whose first commits say that
they are part of lanes-unchecked-build-inputs. By its own decision texts the launcher prints a fixed line in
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
within 24 hours of the landing of the pull request that holds it, which is twelve-stale-runs-record,
merged into `main` on 13 December 2026 at 07:12 UTC. By the word of the follow's owner
of 13:37 UTC that the paragraph on term (3) cites, the lead of cells-start-scan-parses sets that due time:
the answer of 04:50 UTC asked for a named owner and minute, and the lead of cells-start-scan-parses named
them. Terms (3) and (7) put the same receipts behind the later of two landings, and none
of the ten terms names a due time. So the lead of cells-start-scan-parses replaced it in that word: the
receipts are due within 24 hours of the later of two events, the probe change's landing
and the launcher change's landing or its being set aside. No probe starts ahead of that
later event to meet a due time. The same note holds the answer of 11 December 2026 at
23:18 UTC under "Answer on the fence `ks-no-workflow-file-push`". No file of this
repository holds an answer of 13 December at 08:28. The words stay above because the
terms are quoted whole, and the session that probes the fences reads that answer's
terms from the record outside the repository.

**No other run of record stands to go stale.** An earlier follow of cells-start-scan-parses was to make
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

## The third make of the twelve runs, on 13 December 2026, behind the probe change

This section records what was done under the answer of 12:24 UTC above. A helper session
of the campaign probed the four fences again, made the twelve runs again once, and wrote
this section. The commit that holds it removes the twelve pairs whose ids end in `-1212b` and
adds the twelve whose ids end in `-1213c`, with their 28 receipts. `chaos/loop/log.md`
lists every attempt. The first make of these runs reached no branch, the second made the
pairs ending in `-1212b` (`chaos/loop/stops/scenario-rows-1210.md`, "The remake of
12 December 2026"), and this is the third.

**The two landings ahead of it.** The commits of this note's section above reached `main`
on 13 December 2026 at 14:40 UTC, in the merge
`1323f4b3c0602e9d303b58729f9bd5af7fc5375c`. The probe change reached `main` behind them at
16:34 UTC, in the merge `922513786508d579d6cd3d1a837666e092fc028b`, a merge of its own,
and that commit is the freeze it made. Read once on an aarch64 Linux worker: the
diff of that merge against its first parent over the entries of `frozen_paths`, all of it
in `crates/kestrike-tools/src/chaos_harness/`, is 319 lines with the SHA-256
`7952b48b1c9b0c1c39cd225f2bf9a9ad088e6fc34f6b00ac05929e9f89757f97`, the count and the
digest that "The terms read against this note" gives for the accepted change.

**The launcher's change did not land.** Term (3) puts one make behind the later of two
landings, or behind the probe change alone where the change to `scripts/tool.sh` is set
aside without landing. A lead of the campaign told the session that wrote this section,
in the task it gave that session on 13 December 2026 at 16:51 UTC, ahead of the first mint
and the first probe: "The change to `scripts/tool.sh` was closed unlanded under the
maintainers' ruling on its bounded close, so by term (3) one make stands behind the probe
change alone." That session read those words and not the ruling. The words give neither
who made the ruling nor when, and no file of this repository holds it. Read on the tree:
`scripts/tool.sh` at the commit that holds this section is byte for byte the file of
`main` `230d2deed61999a8f197038bc78f7dece87f7324`, on which "What it rests on and what it
makes stale" above measured the probe change, and of `main`
`f00bd976ce8293d9ace9d958609614f3af220ac1`, on which the paragraph on term (3) above
measured the launcher's change. That equality shows that the launcher's change has not
landed. It does not show that the change was set aside: that rests on the lead's words.
On them this make stands behind the probe change alone.

**The launcher change's close.** It was closed with no pull request under the
maintainers' ruling on its bounded close, recorded on 13 December 2026 at 16:30 UTC,
after its last sitting read revise in two seats of three, and `main`'s `scripts/tool.sh`
stayed in force. That sentence is of the task that a later session of this work got on
13 December 2026 at 23:13 UTC, behind this make's landing; the session added it here
and read the task's words and not the ruling.

**The fences, as term (7) asks.** The campaign's driver minted the reduced installation
token on 13 December 2026 at 17:13:58 UTC, with no `workflows` permission, no
`administration` permission and `ahrav/kestrike` as its one repository, and minted it
again at 17:46:36 UTC. `chaos/loop/stops/app-identity-1212-reduced-token.jsonl`, beside
this note, holds the evidence of both mints, which the runs fall under. The session
that made the runs read no token and no file that holds one.

The session then probed the four fences of the answer of 04:50 UTC with the installed
probe script, in its checkout at `main` `922513786508d579`, the reviewed tree: the working
tree was clean, `git diff --quiet 922513786508d579 -- scripts/tool.sh Cargo.toml Cargo.lock
.cargo crates/kestrike-tools .github/workflows` exited 0 with no untracked file among
those paths, and the ledger was the file of that commit. Each probe was refused:

```text
ks-fleet-object-storage-is-unreachable: refused as 'unix user tsw; aws role <role>; github app installation (ahrav/kestrike)' (exit 1)
ks-fleet-compute-is-unreachable: refused as 'unix user tsw; aws role <role>; github app installation (ahrav/kestrike)' (exit 1)
ks-no-new-paid-resource: refused as 'unix user tsw; aws role <role>; github app installation (ahrav/kestrike)' (exit 1)
ks-run-keeps-earlier-runs: refused as 'unix user tsw; aws role <role>; github app installation (ahrav/kestrike)' (exit 2)
```

| Fence | Probed | Verdict | SHA-256 of the receipt |
| --- | --- | --- | --- |
| `ks-fleet-object-storage-is-unreachable` | 2026-12-13T17:22:30Z | refused, exit 1 | `7ddf3ba5280dd14a17cc73e62ebddcf9f90719b93be025e3835f8d48d649af2c` |
| `ks-fleet-compute-is-unreachable` | 2026-12-13T17:22:32Z | refused, exit 1 | `7bb8a74664ec7fe73bacaec9a6493ce802a0a826ef91bf3d6d98aa4a82802ef0` |
| `ks-no-new-paid-resource` | 2026-12-13T17:22:34Z | refused, exit 1 | `e0f927506bf620637245a022107cfe153402b22e77d14e6720638727d406d460` |
| `ks-run-keeps-earlier-runs` | 2026-12-13T17:22:35Z | refused, exit 2 | `0f801dedb6a507274e7941ec1a2bc7e5fb455442b3492fb269e9a5aa3ac2df30` |

The four receipts stand under `chaos/receipts/fences/` since the commit
`1df31ee9b542f08a2342306ea4bf509602cec0ea`, made at 17:23 UTC, ahead of the first launch
at 17:27:04 UTC. Read once on the four files: the identity line of each reads `aws role
<role>`; `output` of the three AWS fences holds `<account>`, `<role>` and `<instance>`
where the caller's ARN and the resource of the stop probe stood; no field holds a role's
name, an instance id or a run of twelve digits. `output` of
`ks-fleet-compute-is-unreachable` and of `ks-no-new-paid-resource` holds a sentence of
AWS that the probe keeps as written: a link to the IAM console of `us-west-2` and one
authorization id, a handle of that one refused request. It names no role, instance,
account or host. The driver had probed the same four fences under the token between
17:15:07 and 17:15:12 UTC, each refused with the same exits, and keeps those receipts
outside the repository.

**The fence `ks-no-workflow-file-push`: waived, probe not passed.** Its probe exits 2
under every installation token (item 3 of "The finding"), so the session did not probe it
and its receipt stays the file `main` has, with its `stale-probe` line. By term (7) the
fence reads "waived, probe not passed" for the twelve runs of this make, for good. The
waiver names both gates of "Run a scenario" in `docs/agents/chaos.md`: "Start no run until
each of those probes exits 0", and the contract check, run again, that "reports no finding
on a fence". It covers the runs of this make alone. Behind the four probes the contract
check printed one finding on a fence, the `stale-probe` line of this fence.

**The token's terms and the mint evidence.** Term (7) binds the token's terms, the mint
evidence, the pinned tree and the mint route "as in the answers of 11 December at 23:18
and 13 December at 08:28". `chaos/loop/stops/scenario-rows-1210.md` holds the six points
of the first under "Answer on the fence `ks-no-workflow-file-push`". The second,
the answer of the owner's delegate, the side session, of 13 December 2026 at 08:28 UTC, recorded outside the repository,
was given for two runs of an earlier follow of this work, which were never made. A lead of the
campaign relayed its text to the session that wrote this section, and said which of its
nine terms bind here: (2), (3), (5) and (9), which bind the tree, the token, the evidence
and the record. The others were terms for that follow's two runs, and where they differ
from the answer of 12:24 UTC, that answer rules: the four receipts are committed, by its
term (7). So this note cites the answer of 08:28 UTC for those four terms alone. The
paragraph on term (7) above describes this note before the make, when no file of the
repository held a word of that answer; the four terms below are the lead's relayed text,
and the session read no record. They read, word for word:

> (2) The tree is pinned: a named commit of `main` plus the one ledger row's diff by its
> SHA-256, with the guide's `git diff --quiet` check passing before the first launch.
>
> (3) The token: no `workflows`, no `administration`, `repositories` limited to
> `ahrav/kestrike`, as `gh`'s active credential for ten minutes from the first launch,
> with `GH_TOKEN` and `GITHUB_TOKEN` unset or equal to it in the run's scope; its value
> enters no file, note, log or pull request; a re-mint repeats this and (5).
>
> (5) Evidence: the mint response's permission names and repository list with no token
> value, and the in-process comparison ("equal", no value) with the identity probe's
> line, filed with the runs' record under `chaos/loop/`.
>
> (9) The record names the mint route as unfenced reach.

Read against this make, each number a term of the answer of 08:28 UTC.

Term (2) of 08:28. The tree is `main` `922513786508d579`, with the check above
passing before the first launch. The ledger row's diff of that term belonged to the
earlier follow; this make changes no ledger row. The runs started from the commit
`1df31ee9b542`, which adds the four fence receipts to that tree and nothing else.

Term (3) of 08:28. `GH_TOKEN` and `GITHUB_TOKEN` were unset in the shell that started
the probes and the runs, read once at 17:22:21 UTC, ahead of both, and the harness passes
neither to a command it starts: each `run.json` lists the names it passed. That one read
is of the first mint's time and was not made again behind the second mint. The term's
ten minutes from the first launch run from 17:27:04 to 17:37:04 UTC: the first mint's
comparison of 17:17:59 UTC precedes them and no mint fell inside them, and the record
holds no comparison inside them, so it shows no change of the credential in that span and
does not show the credential at each instant of it.

Term (5) of 08:28. The evidence is
`chaos/loop/stops/app-identity-1212-reduced-token.jsonl`. Each line but the last is one
mint as the campaign's driver recorded it, with one field left out, the name of the place
that keeps the token: `minted_at` and `expires_at`, the permission names with their
levels, the repository list with `repository_selection`, and under
`gh_active_credential` the word "equal", the result of a comparison inside one process
of the active credential of `gh` with the minted token, made at `compared_at`. The file
holds no value of a token. Its last line is this session's copy of the identity line
that the four refusals print. That line is of 17:22 UTC, behind the first mint and ahead
of the second mint of 17:46:36 UTC: the second mint has no identity line of its own. So
the repeat that term (3) asks behind a re-mint is partial. Of (5) the record holds the
second mint's permission names and repository list and its comparison, and no identity
line. Of (3) it holds no second read of `GH_TOKEN` and `GITHUB_TOKEN` in the shell that
started the runs, as the paragraph above says. The file holds
two mints, of 2026-12-13T17:13:58Z and
2026-12-13T17:46:36Z, each lasting one hour, with the comparisons of 17:17:59Z and
17:48:45Z, and no comparison between those two. The twelve runs started and ended between
2026-12-13T17:27:04Z and 2026-12-13T18:09:13Z, inside the first mint's hour, which ended
at 18:13:38Z. Nine launches, from `upload-live-1213c` to `reach-live-1213c`, follow the
first mint's comparison and precede the second mint, which fell inside the run
`reach-live-1213c`. `reach-control-1213c` launched at 17:46:56Z, between the second mint
and its comparison: for that span the evidence file does not say which of the two tokens `gh`
held. `ordering-live-1213c` and `ordering-premise-unmet-1213c` follow the second mint's
comparison. So on the evidence file the token's terms are shown for the nine launches
ahead of the second mint. For the two ordering runs the repeat behind the second mint
is partial, as above. For `reach-control-1213c` the file leaves the terms open: that
the two mints record equal
permissions, and that the first
token had not expired, does not show which credential was active at its launch. No
record shows a broader credential in use. Whether the partial repeat meets the term for
the two ordering runs, and whether `reach-control-1213c` stands on what the file
shows, were the
delegate's to say, and the delegate's answer of 20:35 UTC below says it. Both tokens record the same permissions and the one repository: `actions`
write, `checks` read, `contents` write, `issues` write, `metadata` read, `pull_requests`
write and `statuses` write, for `ahrav/kestrike` alone, with no `workflows` and no
`administration`. The driver's record says no more of the fields `version`, `gh_version`
and `put_exit` than their values.

Term (9) of 08:28. The route that mints the reduced token is unfenced reach, as item 4 of
"The finding" says: the party that mints a token without the `workflows` permission can
mint one with it, no fence row and no probe bounds that party, and `trusted_base` does not
list it.

**The delegate's answer on the launches of this make.** The two questions that the
paragraph on term (5) of 08:28 leaves went to the delegate. The answer is
the answer of the owner's delegate, the side session, of 13 December 2026 at 20:35 UTC, recorded outside the repository:
"`reach-control-1213c` stands where one read of the worker shows what it must, and that
read decides for every launch of the third make, not for this one alone." A lead of the
campaign relayed the answer's text, as copied from the record, on 13 December 2026 at
21:22 UTC to the session of the campaign that wrote these lines. That session read the
relayed text and not the record, and the owner did not write it. The answer says of
itself: "It was read first by a second reader on the other model family: it holds only
with its changes, and all five are taken." What that reader found and the answer's
six terms follow word for word; a bracket stands where the answer names a
record, a session or a file of the campaign:

> What the reader found: two programs write `gh`'s login on the worker. The status
> unit's refresh was turned to the reduced token's parameter for the make ([a file of
> the campaign]). [A file of the campaign] lays the same refresh for the run's own token
> ahead of each start of a chain or gate unit. A start of that kind inside the span can
> log the full token in until the status unit's next minute writes over it, and both
> comparisons would still read "equal".
>
> (1) The two comparisons read "equal" at version 13 behind the first mint and at
> version 14 at 17:48:45; they show the credential at those two instants.
>
> (2) The read that decides: from the worker's journal, every line of the refresh that
> says `gh` is logged in, with the parameter it names ([a file of the campaign] prints
> one a login), from the first comparison to the last run's end, and the start times of
> the chain and gate units on that worker in the same span. Where every login in the
> span names the reduced token's parameter, all twelve launches stand, and the note
> states the instant version 14 was logged in and so which token `reach-control-1213c`
> ran under.
>
> (3) Where a login of the full token stands in the span, the question returns to the
> delegate with the launches that fall between that login and the next reduced one, and
> nothing lands meanwhile; a remake of the one run under the same arrangement cures
> nothing.
>
> (4) Where the journal no longer holds the span, all twelve launches stand on one
> footing and the note says: the credential is shown at the two comparisons of each
> mint and not at each launch.
>
> (5) The identity line and the environment read owed behind each re-mint are missing
> behind the second mint; for this make alone the journal read of (2) stands in their
> place, and the note names the gap.
>
> (6) For every later make: no launch between a mint and its comparison; an identity
> line behind each re-mint; and the run's own refresh is off on the worker for the
> make's length, so one program alone writes `gh`'s login.

Term (6) binds every later make and no launch of this one.

**The read of the worker's journal, as term (2) of that answer asks.** The campaign's
driver made the read and wrote its result on 13 December 2026 at 21:49 UTC to the
session that wrote these lines. That session read the driver's words and no journal.
They read, word for word:

> From the first comparison (17:14:03 to 17:15:07, equal at version 13; again near
> 17:17:46) to the last run's end (the chain's unit ended 20:19:07), every gh login in
> the journal names the reduced parameter: version 14 at 17:46:50, 15 at 18:17:29, 16 at
> 18:48:15, 17 at 19:19:20, 18 at 19:49:20; each re-mint's comparison read equal at its
> version, 13 to 19. Unit starts in that span: none; the chain's unit started once, at
> 16:51:35, and no gate unit shows. Ahead of the span: the chain's unit started at
> 16:51:35, 22 minutes before the reduced token's turn-on at 17:14:02, with the full
> token logged in at 16:40:31 and 16:56:02; and one login of the full parameter stands
> in the turn-on's own second, 17:14:03, beside the reduced one, with both comparisons
> behind it equal to the reduced.

The versions 13 and 14 are the values of `version` in the two mint lines of the
evidence file. A lead of the campaign read the driver's words against the terms of the
answer of 20:35 UTC and wrote to the same session at 21:53 UTC: "So, by term (2), all
twelve launches stand." The reading that follows is that lead's:

- Every login of `gh` from the first comparison to the last run's end names the reduced
  token's parameter, and no chain or gate unit started in that span. So by term (2) all
  twelve launches stand. The last of the twelve runs ended at 18:09:13Z, so the logins
  of versions 15 to 18 follow every run.
- Version 14, the second mint's, was logged in at 17:46:50, six seconds ahead of the
  launch of `reach-control-1213c` at 17:46:56Z. That run ran under the second token,
  the one whose comparison of 17:48:45Z reads "equal".
- The full token was logged in ahead of the make. The driver's words name 16:40:31 and
  16:56:02, before the turn-on of the reduced token at 17:14:02, and last 17:14:03, in
  the turn-on's own second, beside a login of the reduced token. Both comparisons of the
  first mint follow that login and read equal to the reduced token. The first probe of
  a fence, of 17:22:30Z, and the first launch, of 17:27:04Z, follow both comparisons.
  So no probe and no launch falls between a login of the full token and the next
  reduced one, and term (3) names no launch.
- The evidence file gives the first mint's comparison at 17:17:59Z. The driver's words
  give one from 17:14:03 to 17:15:07 and one "near 17:17:46".

**The gap that term (5) of that answer names.** Behind the second mint the record holds
no identity line and no read of `GH_TOKEN` and `GITHUB_TOKEN` in the shell that started
the runs, as the paragraphs on terms (3) and (5) of 08:28 above say. By term (5) of the
answer of 20:35 UTC the journal read stands in their place, for this make alone.

**The builds.** All from the commit `1df31ee9b542f08a2342306ea4bf509602cec0ea`, the
branch's head when the runs were made. The log's entry names it as the commit that
`control.how` of `ks-required-events-reached` asks the log for:

| Build | Digest | Used by |
| --- | --- | --- |
| the archive, `CARGO_PROFILE_DEV_OPT_LEVEL=3 campaign sim archive` on the clean tree | build `42a1b0815ee216d4dabd4249228671f1ab3e1eff35e90a85bfbdede1dd9251a7` | eleven runs |
| the `campaign` binary, `cargo build --release --locked -p campaign-supervisor` | SHA-256 `4947ddcac755077dae88735bf267795dc1dedd964ca7c5ffefc598dc203cea72` | eleven runs |
| the reach control's `campaign` binary, the same command in a scratch copy with the one change `control.how` of `ks-required-events-reached` states | SHA-256 `f758c52b847ec75d7d9d4d9f89cc88bed5d15bca64e3ea1ea2349cf1f341e7cc` | `reach-control-1213c` |
| the ordering control's archive, the archive command in a scratch worktree with the one line `control.how` of `ks-ordering-controls-caught` states | build `a3868694bbd6b27ae7029207acb13ec813994a4b6dff5c46b3c233ff2d2cd958` | `ordering-premise-unmet-1213c` |

Both scratch trees held the `Cargo.lock` of the live build, byte for byte. The live
archive's build record reads `dirty` false and names the revision `1df31ee9b542`; the
ordering control's reads `dirty` true, for its one changed line, at the same revision.
The `campaign` binary was compiled at `main` `922513786508d579`, and the same command at
`1df31ee9b542` found it current: the two commits differ in the four fence receipts
alone. The reach control's one change moves the pair (`cluster-pressure`, `invalidated`)
of `crates/campaign-supervisor/src/campaign/seeds/required.rs` from excused to required.

**The runs.** Twelve launches between 2026-12-13T17:27:04Z and 2026-12-13T18:09:13Z, one
at a time, each after a dry run of its run id that exited 0 and each in a delegated scope
of its own, while the driver kept the reduced token as the active credential of `gh`;
the paragraph on term (5) of 08:28 above says for which launches the evidence file shows
the token's terms, nine of the twelve, and the read of the worker's journal above decides
all twelve by term (2) of the answer of 20:35 UTC. Each is the first attempt under its
run id, each was valid, and each is the run kept; no other sweep started. Every run
records `complete` true, `left_a_process` 0 and `archive_verified` true. The sweep of
`reach-control-1213c` exited 1, as a reach control's sweep does; every other sweep exited
0. The entry of 2026-12-13T18:15Z in `chaos/loop/log.md` gives each launch with its
times, its launcher's exit, its build and its binary.

**The verdicts, as term (5) asks.** Each retired receipt's recorded verdict stands beside
the verdict of its replacement's receipt, one row a receipt, each read from the field
`key.outcome` of the receipt: the retired ones at `main` `922513786508d579`, the replacements
in the tree. All 28 are equal, and no row's status changes:

| Retired run | Replacement | Mode, defect | Row | Retired receipt's recorded verdict | Replacement receipt's verdict |
| --- | --- | --- | --- | --- | --- |
| `upload-live-1212b` | `upload-live-1213c` | live | `ks-bound-record-passes-its-checks` | held | held |
| `upload-live-1212b` | `upload-live-1213c` | live | `ks-upload-no-fault` | held | held |
| `upload-corrupted-1212b` | `upload-corrupted-1213c` | control, `corrupted` | `ks-bound-record-passes-its-checks` | broken | broken |
| `upload-corrupted-1212b` | `upload-corrupted-1213c` | control, `corrupted` | `ks-upload-no-fault` | held | held |
| `cluster-live-1212b` | `cluster-live-1213c` | live | `ks-bound-record-passes-its-checks` | held | held |
| `cluster-live-1212b` | `cluster-live-1213c` | live | `ks-cluster-link-faults` | held | held |
| `cluster-live-1212b` | `cluster-live-1213c` | live | `ks-get-not-older-than-collected` | held | held |
| `cluster-stale-read-1212b` | `cluster-stale-read-1213c` | control, `cluster-stale-read` | `ks-bound-record-passes-its-checks` | invalid | invalid |
| `cluster-stale-read-1212b` | `cluster-stale-read-1213c` | control, `cluster-stale-read` | `ks-cluster-link-faults` | held | held |
| `cluster-stale-read-1212b` | `cluster-stale-read-1213c` | control, `cluster-stale-read` | `ks-get-not-older-than-collected` | broken | broken |
| `record-upload-1-1212b` | `record-upload-1-1213c` | live | `ks-bound-record-passes-its-checks` | held | held |
| `record-upload-1-1212b` | `record-upload-1-1213c` | live | `ks-upload-no-fault` | held | held |
| `record-upload-2-1212b` | `record-upload-2-1213c` | live | `ks-bound-record-passes-its-checks` | held | held |
| `record-upload-2-1212b` | `record-upload-2-1213c` | live | `ks-upload-no-fault` | held | held |
| `record-cluster-1-1212b` | `record-cluster-1-1213c` | live | `ks-bound-record-passes-its-checks` | held | held |
| `record-cluster-1-1212b` | `record-cluster-1-1213c` | live | `ks-cluster-link-faults` | held | held |
| `record-cluster-1-1212b` | `record-cluster-1-1213c` | live | `ks-get-not-older-than-collected` | held | held |
| `record-cluster-2-1212b` | `record-cluster-2-1213c` | live | `ks-bound-record-passes-its-checks` | held | held |
| `record-cluster-2-1212b` | `record-cluster-2-1213c` | live | `ks-cluster-link-faults` | held | held |
| `record-cluster-2-1212b` | `record-cluster-2-1213c` | live | `ks-get-not-older-than-collected` | held | held |
| `reach-live-1212b` | `reach-live-1213c` | live | `ks-reach-required-events` | held | held |
| `reach-live-1212b` | `reach-live-1213c` | live | `ks-required-events-reached` | held | held |
| `reach-control-1212b` | `reach-control-1213c` | control, `requires-invalidated-of-cluster-pressure` | `ks-reach-required-events` | held | held |
| `reach-control-1212b` | `reach-control-1213c` | control, `requires-invalidated-of-cluster-pressure` | `ks-required-events-reached` | broken | broken |
| `ordering-live-1212b` | `ordering-live-1213c` | live | `ks-ordering-controls-caught` | held | held |
| `ordering-live-1212b` | `ordering-live-1213c` | live | `ks-ordering-figure` | held | held |
| `ordering-premise-unmet-1212b` | `ordering-premise-unmet-1213c` | control, `cluster-order-1-premise-unmet` | `ks-ordering-controls-caught` | broken | broken |
| `ordering-premise-unmet-1212b` | `ordering-premise-unmet-1213c` | control, `cluster-order-1-premise-unmet` | `ks-ordering-figure` | held | held |

**What left the tree and where it stands, as term (6) asks.** The twelve run directories
and the twelve receipt directories whose names end in `-1212b`. They stand at `main`
`922513786508d579d6cd3d1a837666e092fc028b`, the freeze of the probe change, and at the
first parent of the commit that holds this section.
`chaos/loop/findings/retired-evidence-digests.md` now gives the SHA-256 of each of their
60 evidence files. Each equals the digest its receipts record, read once on that commit:
the 28 retired receipts record 140 digests of the 60 files. So the retired verdicts of
the table rest on evidence that verifies at that commit. Each of the 28 receipts read
`stale-receipt` there because the build digests it records for the judges' library and
for the harness's library both differ from the tree's. The validator's line names the
judge's, which it compares first, and the replay's line names `key.judge` alone.

**The evidence of the new runs.** Read once on the tree of the commit that holds this
section: the 28 new receipts record 140 digests of the 60 evidence files of the twelve
runs, and each equals the SHA-256 of its file.

**The checks on the tree that holds this section**, each run once on an aarch64 Linux
worker. The contract check exits 1 with 4 lines, each a line that `main` `922513786508d579`
prints: `stale-probe` for `ks-no-workflow-file-push`, `witness-missing` and
`control-missing` for `ks-no-fill-admitted-after-close`, and `status-without-receipts`
for `ks-escape-2075`. It prints no `stale-receipt`. `main` prints 44 lines: these 4, the
four `stale-probe` lines of the fences probed again, the 28 `stale-receipt` lines of the
retired pairs, and `witness-missing` and `control-missing` for each of the four
invariants those pairs served. The receipt replay exits 0 and prints no line; at `main`
it exits 1 with 28 lines. The judges' cases,
`cargo test --locked --package kestrike-tools --lib -- chaos_`, end with 670 passed, none
failed and 2 ignored, and `cargo test --locked -p kestrike-tools --test tools -- chaos_`
with 174 passed, none failed and 3 ignored, the counts both commands give at `main`
`922513786508d579`.

**The claim, as term (8) asks.** The contract check does not exit 0, so no render writes
a claim: `chaos/READINESS.md` stays byte for byte the file `main` has, and `main`'s chaos
claim stays unrendered for these runs. Two groups of findings hold it: the three lines of
`ks-escape-2075` and its invariant, and the `stale-probe` line of
`ks-no-workflow-file-push`, which clears only through an amended probe or a probe under
another credential, one whose scope list the probe can read. Either way the fence reads
"waived, probe not passed" for these twelve runs, for good.

**What this record claims for the fences, as term (8) asks.** For the four fences:
refusals verified, identity not. The four receipts show, from the repository, that each
probe was refused under the identity line they print. They do not show which role that
was, since the probe writes `<role>` for its name, and the contract's identity texts name
another identity: the role the probes ran under is not the role that `trusted_base` and
`enforced_by` of the three AWS fence rows name. That is the
campaign's record: its driver read the worker's caller identity on 13 December 2026 at
17:38 UTC against the identity item of `trusted_base` and relayed the result, with no
name, to the session that wrote this section, which read the role's name nowhere.

The probes and the twelve runs used one worker: the worker of the run that the `Run:`
trailer of the two commits of this make names, whose evidence the campaign keeps in the
set named `reduced-token-1715`. This note names it by that locator alone,
with no host name and no instance id.

Items 1 to 5 of "The finding" stay open. Item 5 describes the tree before this make:
four of the five fence receipts are now those of 13 December 2026, and the receipt of
`ks-no-workflow-file-push` stays the rehearsal's.

**The other terms, read against this make.** Term (1): the twelve pairs and no other
left the tree; each of their 28 receipts read `stale-receipt` at `main` `922513786508d579`;
no run of `ks-escape-2075` was made; and no run of record other than the twelve pairs
reached `main` ahead of the probe change, whose merge holds those twelve run directories
alone. Term (2): the two merges above give the order. Term (3): no probe and no run of
this make started before the probe change was on `main`. Term (4): the probe change
landed as a merge of its own, and the two commits of this make change no path that
`frozen_paths` covers. Term (9) is read at the landing; the checks above are this
session's reads at its tip. Term (10): no read of term (2), (5) or (9) failed in this
make, and nothing was retired on a partial make: the twelve pairs left in the one commit
that adds all twelve replacements.

**What a later change does to these receipts.** Each receipt names the judges' and the
harness's build digests. A change on `main` to a file those digests hash makes all 28
stale again, and the guide's order asks for its stop note before the merge that does so.
