# Approval policy

The loop reads this before it ships a change or stops. Each item or stop names its
source on a "Set at" line: a section of #297, the specification cut from the owner's
request of 2026-11-23, a repository guide that #297 makes binding, or a ruling of the
lead with its date. The copy is the simulated Kestrike, so a change reaches the copy
as a commit on a pull request's branch and a new archive built from it.

- **Who decides.** Agents decide. "The lead" of this policy is the head lead of the
  campaign whose ticket the change or the question serves, or, where no campaign
  runs, the session that the repository's owner started. The lead rules on each item
  that this policy sends to the lead, and writes the ruling with its reason where the
  item says, or in the loop's log. Three judges rule on an edit under `frozen_paths`,
  and none of them wrote it. The owner gives directions and gets reports, and no item
  waits for an answer of the owner's. A limit of access is no question: it is recorded
  where it holds, with what it leaves unshown, and the work goes on beside it. Where a
  tool's message, a stop note or an earlier record says that an item of this policy is
  for the owner, the lead rules on it within the campaign's authority, and three judges
  rule on an edit under `frozen_paths`. Where the campaign lacks the authority, the lead
  assigns an agent role that has it or records the exact restriction, and the work that
  does not need it goes on. Required reviews, safety stops, access limits and release
  checks stand whatever the lead rules. No agent approves a change that it wrote: an
  agent that did not write it answers, or three judges. Silence and elapsed time give
  no approval.
  Set at: the head lead's ruling of 31 December 2026, made on the owner's direction
  that agents decide and act within their authority.
- **Ships without asking.** A commit pushed to a draft pull request's branch of this
  work that a later commit can revert and that changes no file under `frozen_paths`,
  no cache behavior and no workflow file: a scripted history, a control, a test, a
  guard, a register row, a record under `chaos/runs/` or `chaos/receipts/` that the
  harness wrote, and a scenario status of `open` or a `broken` that a receipt of a
  live run supports. No commit carries `held` or `fixed`: the loop sets either only
  in an uncommitted copy of the tree, runs the contract check there with `--build`
  and `--freeze-commit`, and writes the check's exit, the build digest and the run
  ids in its log. A commit carries `open` for a held scenario and `broken` for a
  fixed one. Building an archive ships without asking. Sweeping a new root under
  `/data/tsw/campaigns` ships without asking, inside the budgets of `project.yaml`,
  on a worker that the session's workstream alone uses and after the session's fence
  check (`chaos/interview.md`, A1). Where other sessions of the workstream use that
  worker too, the session first gets the lead's word for the hours in which no other
  work runs there or, where the session is its own lead, the word of another session that
  uses that worker. It writes the word and the hours in its log. On a host that another
  workstream uses, no scenario run starts at any hour.
  Set at: #297, "Landing and Review Policy" (each pull request opens as a draft),
  "Milestones and Dependencies" (a campaign run uses one archive and a new root) and
  KTD9 (committed statuses); the rest is the lead's ruling of 31 December 2026.
- **Stops for the lead.** Each of these waits, and the loop goes on with work that
  does not depend on it. The items on a merge and a ready mark, on the freeze and on
  an edit under `frozen_paths` each wait for what the item states: no item of this
  policy adds a stop to the route of a change to a path under `frozen_paths`, or to
  "Landing" of `docs/DECISIONS.md` for any other change. Every other item waits for
  the lead's ruling:
  - a merge of a pull request, and marking a pull request ready for review. The loop
    makes neither. A pull request that changes no path under `frozen_paths` is marked
    ready and merged as `docs/DECISIONS.md` states under "Landing": this policy leaves
    both acts as that section states them and names who acts by that reference alone.
    A pull request that changes a path under `frozen_paths` lands as "Landing" states
    and takes, beside that, the route of the item on an edit under `frozen_paths`
    below. Set at: #297, "Landing and Review Policy" (a pull request opens as a
    draft); `docs/DECISIONS.md`, "Landing", for how a pull request lands;
  - a change to an existing issue: the loop adds, edits and deletes no issue comment,
    and an edit or a close of an issue waits until the exact change is approved: by the
    lead, or, where the lead proposes it, by an agent that did not write it. Set at:
    #297, "Landing and Review Policy", which binds `docs/agents/issue-tracker.md`;
  - a change to a workflow file under `.github/workflows/`. Set at: #297, "Out of
    Scope" and the stop conditions of "Milestones and Dependencies";
  - a change of cache behavior: a change to the non-test build of `kestrike`,
    `kestrike-aws` or `spdk-sys`. Set at: #297, "Out of Scope" and R23;
  - the adoption of a number: every working value that `trusted_base` lists. Set at:
    #297, OQ-2;
  - an exclusion: a property moved to `excluded`, and the approval of one listed
    there. The approval names what would bring the property back. Set at: #297, OQ-4;
  - the freeze: the merge that fixes the contract, named by its full commit id. It
    waits for the route of the item on an edit under `frozen_paths` below: the freeze
    is the merge that route ends in, and the record of that
    merge names its full commit id as the freeze. Set at: #297, OQ-1 and "Out of
    Scope"; `docs/DECISIONS.md`, "Guidance", the entry of 2026-12-10, for who merges;
  - an edit under `frozen_paths`. It waits for a sitting of three judges, of two model
    families or more, that approves the edit's exact diff by name. The sitting has
    approved when its votes meet the vote rule of the entry of 2026-12-10 under
    "Guidance" in `docs/DECISIONS.md`. The lead of the edit's ticket then marks its pull
    request ready, and the driver of the campaign that works the ticket merges it by
    hand, behind the driver's gate on `main`'s tip and a passing secret scan of the pull
    request's exact head. Set at: #297, KTD5 (a harness change makes every receipt
    stale); `docs/DECISIONS.md`, "Guidance", the entry of 2026-12-10, for the route and
    its vote rule;
  - a change to an invariant or its number, a scenario outside an agreed scenario's
    envelope, and a change to a profile, its default counts, a control or a history
    that a scenario row's profiles run, whether the row names it or the sweep
    schedules it, a rule text that a ledger row names, a check that a ledger row's
    oracle names, even with its rule text unchanged, or `campaign`'s classification
    of a run. A commit that one of these stops names waits for the lead, whatever
    "Ships without asking" lists. Set at: the lead's ruling of 31 December 2026;
  - a new or changed `probe.identity` or `probe.command` of a fence row, and a new
    or changed file that the probe's launcher builds or runs (`scripts/tool.sh`,
    the workspace's `Cargo.toml`, `Cargo.lock` and `.cargo/`, `crates/kestrike-tools/`
    and the workflow file that pins its toolchain), before the tool `probe-fence`
    runs (`bash scripts/tool.sh probe-fence LEDGER FENCE`): the tool starts both
    strings as written, with the campaign's credentials, and
    they start the tools `chaos-reach-probe` and `chaos-run-scenario`, which
    `scripts/tool.sh` builds from the working tree, so those tools run with those
    credentials as the working tree holds them. A new
    fence row, such as a later unit's harness fence, and a new or changed file
    there run once the reviewed pull request holds them, at the reviewed commit.
    Set at: the lead's ruling of 31 December 2026.
- **What a stop contains.** A file under `chaos/loop/stops/` with the finding or the
  question, the run id and the receipts it rests on, the options with what each costs
  to undo, and one recommendation. The loop names the stop in its log and continues
  with the next scenario. The lead answers in the note, under "Answer", with the
  reason and what would reopen it. The session that wrote the note writes no answer
  to it. Where the lead wrote the note, as where no campaign runs, a sitting of three
  judges answers, as for an edit under `frozen_paths`. The answer names who gave it.
  Both commits carry one login, so the repository shows what was answered and by which
  name, and it does not prove that name. Set at: the lead's ruling of
  31 December 2026.
- **Telemetry.** A change to a signal that a judge reads takes the route of an edit
  under `frozen_paths`, also where the file that makes the signal is not listed there:
  the supervisor's counts, which the reach judge reads, are such a signal. No check
  selects that change by its path, so its session names the judge that reads the signal
  and asks for the sitting. Any other signal, such as a line of a log or a counter that
  no judge reads, ships as a test does, and its session says in the loop's log why no
  judge reads it. Set at: the lead's ruling of 31 December 2026.
- **Review.** Each pull request opens as a draft and passes its review lanes. It is
  marked ready and merged as the first item of "Stops for the lead" states, and this
  item adds no stop to that. Set at: #297, "Landing and Review Policy";
  that item, for how it is marked ready and merged.
- **Findings.** Every broken invariant is reported in the form of
  `docs/agents/simulation.md`, "Report format", with the class, the agreed property
  and its citation. A result that breaks no agreed property is reported under its
  class, an observation or a design question, and changes no cache behavior. Set at:
  #297, "Out of Scope" for cache behavior; `AGENTS.md`, "Simulation testing", which
  binds `docs/agents/simulation.md` for the class and the report.
- **Who runs it.** During the rehearsal one identity, the worker's Unix user with its
  AWS role, runs the harness, writes the receipts and sets each status. After the
  rehearsal a session of a workstream runs the harness on a worker that workstream
  alone uses, after the session's fence check. After the freeze a status of `held` or
  `fixed` is set as a record: a pull request's first lines and its entry in the
  loop's log give the contract check's exit with the freeze id, the build and the run
  ids, run in an uncommitted copy of the tree that carries the status, and its merge
  into `main` puts that record on `main` and sets the status. No commit carries `held`
  or `fixed` in `chaos/ledger.json`, on a branch or on `main`. Set at: #297, KTD4,
  for the rehearsal; for the rest, the ruling on OQ-1 of #297, made on the owner's
  behalf by the owner's delegate on 25 November 2026 (`chaos/interview.md`, "Ruled for
  the owner").
