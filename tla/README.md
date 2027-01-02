# TLA+ models

Five models check Kestrike's protocols at finite bounds.
[Lifecycle.tla](Lifecycle.tla) composes one remote PUT with one GET of the
published record. [Identity.tla](Identity.tla) models the identities of the
owner's request namespace and the client's board. [Recovery.tla](Recovery.tla)
models one key's records across a process death and its recovery. Its reopen
mode follows repeated single-reach starts and the cold branch's journal clear
and RESET. [Device.tla](Device.tla) models the identity of the device behind
one single-reach shard across enrollments, substitutions and generation
changes. Its loss mode follows evidence and record windows around the
generation change. [LossFence.tla](LossFence.tla) models the loss flip of one
shard behind the loss fence of two zone reconcilers. Each model's section below
states its invariants, bounds and cases.

## Finite verification suite

`tla-check` runs SANY, exhaustive TLC checks, reachability witnesses,
and fault injections. Positive checks have no state or action constraints and
keep deadlock checking enabled.

Reachability cases expect a **named invariant violation**, or for a
transition a named action-property violation: the property denies
an intended scenario. Mutations run in temporary copies; the runner never
modifies the committed specification.

## Running and retaining evidence

Install a JDK and `tla2tools.jar` from the
[TLA+ releases](https://github.com/tlaplus/tlaplus/releases). From the repository
root:

```sh
bash scripts/tool.sh tla-check --jar /absolute/path/to/tla2tools.jar
```

`TLA_TOOLS_JAR` can supply the jar path. `--workers` defaults to `8`;
`--case put` selects a case and can be repeated. `--output` selects a
new evidence directory. Larger cases take minutes and use substantial disk
space; the default suite includes them.

The runner retains exact module and configuration copies, SANY and TLC logs,
coverage, input hashes, jar hash and manifest, runtime version, date, commands,
exit statuses, and state counts in that directory. Only the expected named
outcome, with the exit status TLC reports for it, counts as success; a parser
failure, an unrelated invariant violation or a failure after the named
outcome fails the suite. Every case that completes requires coverage of each
action its `coverage` names. A kill case, a mutation case whose outcome is an
invariant or action-property violation, also needs one counterexample step of
an action that reaches its mutated definition; the runner refuses before TLC
starts a kill case the definition reader cannot read or that no action
reaches (see [the kill rules](#registry-counts-and-kill-rules)). A violation
case that names the actions of its counterexample's last step (`ends`) needs
the trace's last header candidate, the last line of the counterexample's
block that holds the word `state` in any case of letters, inside a quoted
string or outside one, to be one
well-formed step of one of them; the runner and the judge refuse a trace whose
last candidate is another action's step, a lasso's back edge, a header they
cannot read, a line with an open string, a line that holds a header inside a
string, or a line that holds two headers. The check that a kill takes a step
of its mutated action reads no step from such a line either.
A carriage return before a line's end comes off the line, so a trace with
CR LF line ends reads as its LF form.
The reader takes the last candidate of the counterexample's block, the lines
behind the log's one trace heading up to the coverage report or the
state-count summary, whichever comes first, refuses a
log with a candidate behind that block, and cuts lines at LF alone, so a
header behind another line break stays on the line before it; the check that
a kill takes a step of its mutated action reads the same block. The checker
prints a trace ahead of its final summary, and a log with a second trace
heading has no block, so both checks refuse it. Behind the block a candidate
is a line that holds `State` in either case before a number, a colon, a
spaced mark other than a field's, a word and a colon, a glued mark other than
an opening parenthesis, or the line's end, or TLC's `Back to state` marker;
the coverage report's own header and span lines are no candidates. Inside the
block every line that holds the word `state` is a candidate, so a step whose
action, field or value names the word reads as no step; in the traces of the
registered cases the word stands in state headers alone, since no registered
case names it in an identifier or a string. The definition tests check this
for every registered case. The checker numbers a trace's states from 1 with no gap: a block whose first header is another
line than `State 1: <Initial predicate>`, whose steps do not carry 2, 3
and so on in order, or that holds a header candidate that is no step, gives
no step, and both checks refuse it. So does a block with a line that
holds a double quote and is longer than 65,536 characters of the decoded
log. A
trace whose last header TLC never printed reads as the header before it; the
rule establishes the action of the last header in the log, not that the
trace is complete. A liveness case or a case whose
outcome is a temporal-property violation declares no `ends`: its
counterexample is a lasso, and the runner refuses such a declaration. For the
temporal violations of the loss fence and of the reopen mode the runner and
the judge also need TLC's back-to-state line as the last header candidate of
the trace's block, naming a state of that trace: a trace that stutters, or one
with no such line, gives no credit. The temporal controls of the other models
take credit from the declared outcome and exit status alone. Re-run the
entire suite when the checker changes.

TLC prints each coverage line of an action as `distinct:generated`: the
distinct states the action found, then the states it generated. The first
numbers of the lines of `recovery`'s final coverage report, the `Init` line
included, sum to its distinct-state count. An action
is covered when its last coverage line reports a generated state, the second
number.

### Registry, counts and kill rules

`verification/tlc/expected.json` restates each runner case in its `cases` map,
one line per case: `outcome`, the terminal line the case declares; `invariants`
and `properties`, the names the generated configuration checks, in order; and
`distinct`, the distinct-state count, a positive integer, on exactly the cases
that complete. An entry holds `properties` only when the configuration checks
a property, and it holds no other member. `models` lists the `Safety`
conjuncts of each model that defines `Safety` and of no other model,
`uncontrolled` lists the conjuncts no mutation case kills, and `type_kills`
lists the mutation cases whose outcome is the `TypeOK` violation. The
`profiles` lists stay beside the map. The judge applies this static contract
on every judgment, and the receipt verifier applies it through
`credited_modules` where it credits a TLC receipt. Both run in the `tlc` job
on schedule and on a manual start. The case
`the_committed_tree_meets_the_contract_with_a_basis_for_every_kill_case` of
`crates/kestrike-tools/src/judge_tlc/contract_tests.rs` applies it to the
committed tree on every pull request. The contract checks in this order and
refuses the first breach as drift,
by case or conjunct name: each runner case named once, in a tier a profile
runs; an entry per case;
every `.cfg` the base of a case and every base and mutation target present;
the outcome; the presence and form of `distinct`; the two lists and the
entry's members; `models`; the passing baseline; the reading of each kill case
and its mutation outside its property; and `uncontrolled` and `type_kills`.

A count is exact and belongs to the tool pins: a tool bump or a model edit
updates the counts in the same change. The judge compares the count it
derives from each completing case's retained `tlc.log` with the pin and
refuses a difference as an outcome mismatch. A violation case pins no count.
An invariant, action-property or deadlock violation stops an eight-worker
search at the moment one worker finds it, so its count depends on the run;
the temporal-property controls run their final check on the whole graph,
and they pin no count because the rule covers every violation. A count sees
states: a guard edit that removes transitions between states that stay
reachable keeps it, and so does an added fairness conjunct.

After a lane run, print the entries of its cases with the commands below. The
tool `judge-tlc` runs on Linux, and `bash scripts/tool.sh` builds it with
`rustup` and the stable toolchain that `.github/workflows/agent-checks.yml`
pins. The pinned lane needs an environment that can run its x86-64 Linux JDK.
Before starting it locally, export `STABLE` with the exact value of the workflow's
`STABLE` pin.

```sh
GH_TOKEN=$(gh auth token) bash scripts/rust-lane.sh tlc pr
bash scripts/tool.sh judge-tlc pins --evidence evidence
```

`pins` reads the lane's evidence directory (`$EVIDENCE`, default `evidence`).
The TLC lane writes the runner evidence, identity and command records. `pins`
reads the profile from `tlc.argv`, judges the run as `judge` does except for
the comparisons with the `cases` map, and prints each entry,
with the count of each completing case derived from its log, only for a run
that judgment credits. It reads none of the inputs that `judge` binds in its
receipt alone, `pins.txt` and the lane's `commit.txt` among them, so `judge` can
refuse a run that `pins` prints. Every other section of the registry must already hold,
so a new case is in its tier's `profiles` list before `pins` prints its entry.
Every case is in the `pr` tier, so a `pr` run prints every entry.

A kill case is a mutation case whose outcome is an invariant or
action-property violation; it counts as a kill under three rules. Its passing
baseline is a case that completes without a mutation, shares its module, base,
specification, settings and symmetry, generates the same configuration apart
from its invariant and property statements, runs in every profile that runs
the mutant, and checks the killing property in the kill's own kind: an
invariant directly or as a `Safety` conjunct, an action property as a
property. The mutation anchor occurs once in the target and lies in one
definition, which the killing property does not reference through any chain
of definitions, `Init` does not reach and an action of `Next` does reach; the
replacement changes no other definition; the case runs the target's
`Spec == Init /\ [][Next]_vars`, and its generated configuration selects
`SPECIFICATION Spec` alone and overrides no definition of the target in a
`CONSTANT` statement; and the target module defines the property and `Next`.
A mutation case whose outcome opens as an invariant or action-property
violation that the rules cannot read, such as a violation by the initial
state, is drift, and so is a kill target that instantiates a module with
`INSTANCE`. The definition reader reads a module from its header to the first
run of four or more `=` after it. SANY ignores text outside the module, so
the reader refuses, as drift, text other than comments before the header or
after that run. It also refuses a module without either, a name the module
defines twice, a column-0 module line it cannot parse, including a
function definition `F[x \in S] ==`, and a span whose `LET` and `IN` outside
string literals do not pair or that holds an `==` outside a `LET`, which would
fold a second definition into the first. No generated configuration, a case's
extra text included, may hold a constraint or a `VIEW`, which prune or merge
states, or any `CHECK_DEADLOCK` statement, which overrides the deadlock
check; a `SYMMETRY` statement in a case that declares no symmetry, a selector
other than `SPECIFICATION` with the case's specification, and a keyword where
a constant's value stands are drift too. The counterexample takes a step of an action of
`Next` that reaches the mutated definition; the runner and the judge both read
it from `tlc.log`. The receipt records each kill case's baseline and that
action set.

The rules match TLA+ text by top-level definition name after comments are
removed and treat every identifier, and every part of one after an
underscore, such as the `vars` of `[][A]_vars` and `WF_vars`, as a reference
whatever its scope, so they establish textual reachability between
definitions, a by-name approximation of semantic dependency. A local name, a
record field or a word in a string that repeats a definition's name counts as
a reference. An added reference makes the outside-the-property rule and the
`Init` refusal stricter. An added action widens the step rule: a step of an
action that names the mutated definition only through such a collision
satisfies it, and the passing baseline, the named outcome and the other credit
checks still apply. The action set holds the names `Next`'s body names, and
TLC labels each step with the innermost definition its action expands to: a
definition `Next` names whose body is a disjunction of other actions gives its
steps the inner names, and a disjunct of `Next` that is not an operator
application, such as Identity's `Mismatch /\ URetry("RETRY2")`, keeps the
label `Next`, which is no action. A kill whose mutated steps all carry labels
`Next`'s body does not name fails the step rule until each such action is a
definition `Next` names; one matching step anywhere on the trace satisfies
it. The rules read the target module, the root module's definitions and the
generated configuration, and they follow each `C <- Op` substitution as `C`
naming `Op`. The rules accept a
mutation of any size or effect inside one definition: `duplicate-credit` sets a
credit of 2 directly and passes all three. An equal count shows an equal
number of states at the configured bounds, and the models' correspondence to
the implementation remains the assumption the receipt states. An
invariant-list pin fixes invariant names; review of the model diff covers
invariant bodies, and the conjuncts under `uncontrolled` rest on their
baselines alone. A change that edits a model and the registry together passes
the static contract, and the registry diff shows it to the reviewer.

The static contract checks that each completing entry holds a positive
integer count and compares it with no run. On a pull request the `workspace`
job applies the contract to the committed tree: its run of the workspace's
tests holds the case
`the_committed_tree_meets_the_contract_with_a_basis_for_every_kill_case`. The
TLC lane alone compares a count with a run. It runs on
schedule and on manual dispatch, so only a lane run of a profile that holds a
case compares that case's count, and a changed count surfaces after merge
unless the author runs the lane. A lane that is skipped or does not complete
earns no TLC credit. The runner bounds each Java start, and a start that passes
its bound ends the runner with 124, which the judge reads as an interrupted run.
The lane gives the runner command the time left from twice
`TLC_MEASURED_SECONDS`, measured from the start of the lane. The shutdown grace,
the judgment and the closing checks of the lock and the checkout
follow that command. The constant records the longest scheduled
run used to set the allowance.

### Unreached spans

For a credited run, `report.json` holds `unreached`: for each of
`tla/Recovery.tla`, `tla/Lifecycle.tla` and `tla/Identity.tla`, the spans of
model text that the rule below classifies as unreached over the judged
profile's completing cases, as entries `{section, at, text}`, or a refusal
string when they cannot be read. A model's cases are the profile's cases that
target it, complete and have no mutation. `at` is `line:col-line:col` in the
file of the span's module; for a module other than the model, which the entry
lists under the case's target model, the module's name and a space precede
it. `text` is the committed text there, its runs of white space joined into
single spaces on one line. `unreached_read` counts the cases and the span lines
of sections read for the models whose value is a list of entries. The
lane summary prints each entry, each refusal, or, when all three lists are
empty, one line with those two numbers. The member is a report: it decides no
verdict, exit code or credit.

A refusal string `<case>: <reason>` names the first case by name whose kept
log text is missing, is refused by the reader below, lists a section span
outside its module's committed text, or shows a section of its `coverage` as
no section that ran. The form `<case>: the span report failed: <error>`
reports a case whose log text the judgment kept none of, or an unreached
span whose text cannot be read; for the latter its case is the model's first
case by name, a label rather than the cause. The form
`<model file>: <reason>`, with the bare file name such as `Recovery.tla`,
reports a profile with no case of the model or a failure before the model's
cases are selected.

The reader takes the last complete coverage report of each log, the one a
line `End of statistics.` or `End of statistics (` ends. A section is a
header with two counts other than `Init`, named by its operator and, when the
header carries one, its parenthesized location; it ran in a case when its
second count, the states it generated, is positive there. A span is a location
TLC lists in a span line under a section, with the line's count and its
nesting depth; the span lines under `Init` and under invariant and property
headers stay outside the rule. An
occurrence of a span S in a section's listing is a span line whose location
contains S, under which no nested line's location also contains S; S is
evaluated in a set of listings when an occurrence of S, or of a listed span
inside S, has a positive count. A span is unreached when:

- its section ran in one case or more, it lists the span with 0 in a case
  where it ran, and the span is not evaluated in that section's listings of the
  cases where it ran; or
- its section ran in no case, and the span is not evaluated in any section of
  any case.

Of two unreached spans of one section, one inside the other, the report keeps
the outer one; containment compares module, start and end. A log with a line
of another form inside its last complete report, with a span line above the
report's first header, with no complete report, with a last report that holds
no section, or whose last report does not show an action of the case's
`coverage` as a section that ran is refused by name. An action ran when the
last section of its operator ran, located or not. A log that lists a section
span ending before its start, or lying outside its module's committed file, or
in a module whose file is absent or cannot be read, is refused the same way,
before the rule reads any span of it. Columns count characters, a tab moving to
the next multiple of eight plus one, which matches SANY's columns for text
inside the Basic Multilingual Plane.

The rule was designed on two assumptions about TLC's listing: that TLC lists a
span with count 0 only when it never evaluated it, and that it lists a span
apart from its enclosing span whenever the two counts differ. Experiments with
the pinned TLC refine both. The count of an action-level span, such as a
primed assignment or `UNCHANGED v`, is the number of times evaluation passed
through it on the way to a completed successor state, so such a span lists 0
when TLC evaluated it and a later conjunct then failed. A guard or another
expression span can list a positive count under a section whose header
generated no state: `identity-two-slots` lists `CReturnStale`'s guard
331:8-331:26 with 6,779,920 under a header of `0:0`. Its listed number is not
always the count of its own operand: in `identity-board` the same guard lists
2,118,850 above an operand line with 6,793,990. A span with no successor through
it is reported only when no occurrence of it, or of a listed span inside it, is
positive in the listings the rule compares. TLC leaves out a sub-expression it
never evaluated, so the rule sees such a branch only through the innermost
listed line that contains it, and the report sees action-level spans that TLC
lists even at 0. TLC can also fold a helper's body into the line of the call
site: `WrongOp` lists its call `Count("wrong")` at 183:8-183:21 with 514,380
and no line at `Count`'s body, 75:13-75:50, while `Conflict`, which did not
run, lists that body with 0. The listing
rules come from one pinned version; rerun the suite when the checker changes.
The unreached span report has these limits:

- A span is a location TLC lists. The report names listed spans that meet the
  rule above, and it counts no TRUE and FALSE outcomes of a condition.
- A helper operator that one action calls at several places is reached when
  an occurrence of the helper's own location, or of a listed span inside it,
  has a positive count in the listings the rule compares. A call that TLC lists
  only at its call site's line leaves no line at the body's location, so the
  report can name the body under a section, or a section that ran in no case,
  even when that call evaluated it.
- A section that ran in no case adds an entry only for a span that no section
  of any case evaluates, so such a section whose spans other sections share
  leaves no entry. The case's `coverage`, not this report, checks that an
  action ran.
- The rule's work grows with the square of the number of span lines a model's
  cases list, and the judge reads each log once, up to 1 GiB. The time limits of the lane's
  step and job bound it on the lane: a log with enough span lines to run past
  them ends the lane with no credit. At aggregation, `verify-receipts`
  judges the lane again in a child process limited to `REJUDGE_SECONDS`, in which
  each start of the tool `judge-tlc` is bounded, and a judgment past a bound
  leaves the lane incomplete as `unbound-input`.
- Coverage is blind where a model has no state: session identity and replay
  are outside Lifecycle.
- It describes the model-checking cases at their finite bounds and says
  nothing about the implementation. An empty list shows that no listed span
  meets the rule above. A span listed only in cases where its section did not
  run, while the section ran in another case, is not compared, and the model's
  adequacy is left to review.

## PUT, fill and read lifecycle

[Lifecycle.tla](Lifecycle.tla) composes one remote PUT from client to
publication with one GET of the published record. The client asks for
authority, prepares, supplies payload within the owner's grant, and reports `Published`, `Failed`, `NotStarted` or `Unknown`. The owner
credits each fragment once, fails the upload when a copy with different bytes
arrives after the credited one, submits each write range once with the header
range last, and publishes the client's bytes only when every range completed
under current authority on a volume that is not lost. An ended fill drains until its own writes end. Device
terminals name the serial and range of their command, so a revoked serial's
late terminal reaches only its own write. A read holds its record until every
command ends, hands off chunks in order after their terminals, and delivers
one `Done`. It issues a command while fewer than `1 + Ahead` commands are
issued and not handed off, so a command whose terminal arrived counts until
its handoff; the base configuration reads one command ahead
over two commands, and the `seven-ahead` cases read seven ahead over nine,
the most a volume attaches with.

Payload waits for READY where the session takes no fragment ahead. `Early` is the
count that the session's READY states. Above zero, the client sends its PREPARE with
the BEGIN, supplies the first `Early` fragments with no READY, and takes READY, or
RESULT alone, as the first answer. The owner reads the PREPARE and can wait for the
upload's place: a free run, room, or the room of its class (`claiming`). In that wait it
holds the fragments that came within the count and counts none of them. The admission
(`OClaim`) gives the upload its place among the fills of its key, and fragments count
from there on. A hold can end ahead of the upload, and the end of the upload gives back
what is held. An INVALIDATE revokes the fill in the wait as well. A client whose upload
ended without an answer asks the owner to give it up (`CLeave`).

```text
client  BEGIN -> AUTHORITY -> PREPARE -> READY -> DATA within grant -> ACK base
ahead   BEGIN, PREPARE, DATA within the count -> READY or RESULT
owner   PREPARE read -> hold DATA, count none -> admission -> READY
owner                       credit once -> submit payload ranges -> header last
device                                     terminals keyed by (serial, range)
owner   all ranges written, current authority, no conflict, no loss -> publish -> RESULT
read    admit -> current + read-ahead commands -> chunks in order -> one Done
```

Messages stay in a set once sent, so redelivery stands for retransmission and
replay; a configuration with `Expiry` drops the owner's retained terminal row
and its replies, after which a retransmission learns `UnknownOutcome`.
Payload ranges submit in any order once their fragments arrived and the grant
ignores receive pressure; both over-approximate production, which consumes
the contiguous prefix and grants `base + window - held`. A copy with
different bytes reaches the owner only after the copy it credited: an
authenticated DATA frame comes only from the uploading session, and source
custody keeps a fragment's bytes fixed while retained, so a differing copy
that arrives first is indistinguishable at the owner from the client's own.
Source custody is the per-fragment slot, held while retained and while the
NIC reads it. Byte geometry is the fragment and range sets with `Cover`.
Session identity and replay are outside the model, and so is the end of a session,
which gives back what the owner holds. An INVALIDATE ahead of the PREPARE is outside it
as well. No refinement mapping to the implementation is claimed.

Each action of `Next` maps to the code that performs it, or to a declared
abstraction, in one row of
[the model links registry](../verification/models/links.json), which
`bash scripts/tool.sh model-links check` holds to the model, to the runner's
coverage and to the cited code. Two actions are abstractions: `NConflict`, a
copy of a credited fragment with other bytes, which only a holder of the
session's keys can send and no production code sends, and `Done`, the step
taken in the named terminal stutters `Finished` and `Held`. Each row's note
explains the pairing and records the differences between the model and the
cited code that its reviewer found, which need not be all of them. A passing check shows that each cited item still equals the code
its recorded digest covers. A digest can be pasted without reading the
item, and no check enforces the reading; whether each pairing is right and
whether the model matches the code stay outside the check.

| Invariant | Guarantee |
|---|---|
| `PublishedComplete` | The PUT's serial publishes only with every fragment credited once, every range written, no conflict, current authority and a volume that is not lost. |
| `PublishedNeedsResult` | A client `Published` needs that publication; full receipt is not enough. |
| `PublishedClientBytes` | The PUT's serial publishes the bytes the client sent. |
| `FailedMeansUnpublished` | A known failure or `NotStarted` means the serial never published. |
| `SupplyWithinCount` | Payload supply follows the PREPARE, and ahead of READY it stays within the count that the session states. |
| `CreditBehindAdmission` | No fragment counts ahead of the PREPARE's admission. |
| `HeldGoesBack` | An upload that ended holds no fragment, and one that counted is held no more. |
| `SourceCustody`, `NoDataAfterEnd` | A source slot frees only once retention and NIC access both ended; an ended upload holds no slot it could send again. |
| `WriteCustody` | An ended fill holds no outstanding write. |
| `SuccessorIsolated` | A successor publishes only after its own write's terminal. |
| `HeaderLast` | The header range submits after every payload range. |
| `OneDone`, `ChunksVerified` | One `Done` and no chunk after it; chunks follow their terminals. |
| `ReadHeld` | A read has at most `1 + Ahead` commands issued and not handed off, and so as many outstanding at most. |
| `ClosedIsFinal` | Close releases the upload, so a closed client's outcome is final. |

Each lifecycle case enables only the faults its obligation
needs, over two fragments, two write ranges (three in `put-three-ranges`),
a grant window of one fragment and two read commands. `put-zero-bytes` is a
header-only upload. The `put-early` cases take fragments ahead: one of two, the only one
of an upload of one, two of two past a grant window of one, and one beside an
INVALIDATE. The code grants a count of 1 today, to uploads of one fragment.
`get-seven-ahead` is a header-only upload and a read of
nine commands that holds seven beyond its current one. The inverted invariants in
[LifecycleMC.tla](LifecycleMC.tla) witness publication, failure, an
`Unknown` client beside a publication, a cancelled upload that published,
full receipt with a write held, an unproven stop holding its commands, a conflicting duplicate, a late write of the
revoked serial beside its successor, a cancel with two reads out, a loss
after an accepted submit, a header-only publication, a publication that the client
learns with no READY, also behind its own CANCEL, one with no READY whose RESULT
comes behind the client's unanswered end, a held fragment behind the admission, a held
one of a revoked upload and of one past its deadline, a CANCEL behind an unanswered end that finds the
upload published, and, seven ahead, a
read with eight commands outstanding and a complete read. Mutation cases
publish a missing range, credit a duplicate, let a later differing copy
replace the credited bytes, publish under revoked
authority or on a lost volume, hand off an unverified chunk or a chunk after `Done`, issue a
ninth read command beside eight issued and not handed off, treat full
receipt as publication or `Unknown` as failure, free a source slot the NIC
still reads, keep a slot sendable after the upload ended, end a fill with a
write out, count a fragment ahead of the admission, keep a held one behind the end, supply past
the session's count, let a late terminal end the
successor's write, decide a closed upload from a retained RESULT, and admit a
read at an untyped version; each must violate its named invariant or property.

`deadlock checking` stays on. The named terminal stutters are `Finished`
(the client closed, the owner ended and nothing is outstanding) and `Held`
(an unproven stop holds commands).

### Final liveness

`FairSpec` adds weak fairness for the client, owner, Tick and Poll work and
delivery (`Service`), an advancing owner clock (`Clock`), an eventually
supplying client (`Supplier`), eventual device terminals (`Device`) and
abandonment of an `Unknown` upload. The liveness cases run with `-lncheck
final`, no symmetry and no constraints. `live-drain` checks that the upload
decides, an ended fill and the read drain, and a decided upload closes; its
`Decides` and `Drains` rest on the owner deadline, which `Clock` makes
eventual. `live-publish`, without deadlines or write faults, checks that the
upload publishes and learns it. `live-drain-seven-ahead` checks `Drains` and
`ReadDrains` for a header-only upload and a read of nine commands that holds
seven beyond its current one. Each control drops one assumption or adds one
fault and must violate its property: `stalled-supplier` (`Publishes`), `result-expiry`
(`Publishes`), `retained-unknown`, where an expired result leaves `Unknown`
without abandonment (`Releases`), and `unproven-stop` (`Drains`).

### Profiles

Every case is in the `pr` tier, so `--tier pr` and `--tier scheduled` run the
same cases. Each TLC obligation record names the `pr` module.
`scripts/rust-lane.sh tlc pr|scheduled` runs a profile with the pinned Rust
toolchain and the JDK and jar from `verification/tlc/expected.json`. Run the
lane where the pinned x86-64 Linux JDK can execute.
The tool `judge-tlc` credits
it when the installed JDK tree, the jar, the models and each case's generated
configuration match that declaration and the run meets the
[registry and kill rules](#registry-counts-and-kill-rules), among them each
completing case's count pin and each kill case's mutated step.

The pinned jar was built from tlaplus commit `52a6ba2d8259` on 2026-12-27 and
is the `tla2tools.jar` inside the editor extension's archive
`tlaplus.vscode-ide-2026.12.270157.vsix` at open-vsx.org. It holds the tlaplus
commit `bfe0877b3a40`: ahead of that commit TLC can pass a temporal property
that a cycle of states violates, since the scan of the liveness check's graph
could meet a table that was resized under it. The declaration names an asset
of this repository's release `tlc-660e7b331afb`, since upstream replaces its
own `v1.8.0` asset on every master build. The pin is the jar's `sha256`: a
host takes the jar from its cache by that digest, in the entry of
`~/.cache/kestrike-tlc/` that `lane-read tlc-prefix` prints, and the lane
refuses any other bytes. Where the entry is absent, the lane asks the address
through the GitHub API with `GH_TOKEN`. The `quint` lane takes the same jar
from the same entry for its temporal cases. The workflow passes the job's
read-only token to the TLC step and none to the Quint step, so before the
workflow is switched on its Quint step takes the same `GH_TOKEN` line.
Locally, export `STABLE` with the value pinned in
`.github/workflows/agent-checks.yml`, then run
`GH_TOKEN=$(gh auth token) bash scripts/rust-lane.sh tlc pr`. To move the pin,
publish a new release asset and update the declaration's `url`, `sha256`,
`version` and `banner` together. The `banner` is the line with which the jar's
TLC opens each log, `TLC2 Version` with its build and its revision: take it
whole from the log of a run under the new jar. The `quint` lane's judge
credits a temporal case only where its log holds that line. A new jar can
change counts, so in the same change run the lane's `pr` profile under the new
pin, compare each completing case's count with what `pins` prints, and update
the `cases` counts that changed. A lane run whose counts differ from the pins
fails at the judge, and `pins` still prints its entries. Save the evidence
before starting another run. Once the lane accepts the invocation and evidence
directory, it clears the previous TLC output tree and flat run records there
before reading the lockfile.
## Request identity and replay

[Identity.tla](Identity.tla) models the identities that bound every effect of
the owner's request namespace and the client's board. The owner keeps one wire
slot per peer and slot number: its session's highest admitted generation (the
watermark), the live request's table handle and a retained outcome row. A
request's operation, GET or PUT, is fixed at admission; the request table
charges one per-peer share across operations. In the model, a wire identity
admits only above the watermark, below the generation limit, on a free
binding with room, and a refusal changes no identity and moves only its
refusal counters. In the owner, the watermark also rises to a generation
settled from outside the table: an eligible refused or unknown fresh
identity is settled, which on a free binding raises the watermark and keeps
the refusal's row, if the answer has one, and on a held binding records only
the refused generation,
as the registry's `Refuse` and `UnknownAnswer` rows state. At the watermark a frame
of the other operation counts `WrongOperation`. A matching PUT retry replays
the retained row under the row's epoch before its expiry; a changed shape
conflicts; an expired row, an older generation or a fresh one answers
`UnknownOutcome`, which the client takes as `Unknown`. The model's RESULT
stands for each terminal the owner sends: a GET's terminal, a PUT's RESULT,
from which the client decides `Published`, and a PUT's ERROR.
A GET or PUT whose RESULT went
out frees its wire slot while its record drains, marked unbound, so a fresh
generation on the slot admits on share and table room alone; a release names
the draining record by its mark. In the owner, the sent ERROR of a PUT whose
record still drains frees its wire slot this way, and a published PUT's
record is released as its RESULT is queued; the model's `Unbind` applies to
an ended PUT of either terminal, more PUT terminals than the owner unbinds,
and leaves out the owner's raise of the watermark to a generation refused
while the binding was held (the registry's `Unbind` row). A client holds one
live request on a wire slot and raises the slot's generation with each
request, so a GET or a PUT BEGIN of a generation above the watermark of a
slot that binds a GET shows that its client left that GET: `Supersede` ends
the GET with no row and no RESULT and frees the slot while its record
drains, marked unbound, and the fresh generation then meets admission on a
free binding. The action reads the route alone and compares no generation
of the bound record, and a bound PUT keeps its binding. Session replacement clears a peer's
watermarks and rows and keeps its live bindings until they drain. The client's upload decides `Published` only from a RESULT of its exact
peer, wire slot, generation and epoch, and a RESULT resolves `Unknown` while
the client holds the upload, after an abandon as well; the upload keeps one
identity for the run, and retirement with a successor on the same wire slot
is the delayed-RESULT history's. The client board attaches a core number to each
request namespace; request generations restart with a new core, so a returned
lease credits the live request only under the lease's core and generation and
otherwise frees one orphan. The fill and read inside a request, and the
outcome it reports, are the Lifecycle model's; here a request ends in
one step that retains its row's operation, epoch and expiry and sends a RESULT.

Each action of `Next` maps to the code that performs it, or to a declared
abstraction, in one row of
[the model links registry](../verification/models/links.json), under
`bash scripts/tool.sh model-links check`, which
[the Lifecycle section](#put-fill-and-read-lifecycle) describes with the limit
of what a pass shows. Three actions are abstractions:
`Tick`, the owner's clock, which reaches the owner as the time each call
receives; `Stray`, a PUT retry the upload did not send, naming any wire
identity of the peer's current session other than the upload's own when it
is sent, which the network or another client sends; and `Done`, the terminal
stutter.

| Invariant | Guarantee |
|---|---|
| `ExactBinding`, `OneBindingPerHandle` | A live binding names its peer, slot and, while its session lasts, its watermark; every live record is bound once or, once its terminal went out or a later request superseded it and the slot was freed, marked unbound, never both, and a marked record has ended. |
| `OneAdmission` | Each PUT's wire identity admits at most once per session, and a GET's once more for each give-up of its own ended record. |
| `Capacity` | GET and PUT share the table and each peer's share. |
| `PutCaps` | PUT records, ended ones included, stay within the global cap `PutCap` and the per-peer cap `PeerPutCap` until `Release` frees them. |
| `ResultHasAdmission`, `NoExpiredReplay`, `NoCrossedReplay` | A RESULT names an admitted identity of its epoch; a replay answers only from a current row of the frame's epoch and operation. |
| `ExactRelease` | A release frees only the record admitted under the table generation it names; with `OneBindingPerHandle`, only the handle it names, bound or marked, and a successor's binding on the freed slot stays. |
| `PublishedNeedsResult` | The client's `Published` names a RESULT of its exact identity and epoch. |
| `OrphanConservation` | Orphans equal the leases of closed requests still handed out. |

Cases run owner identity without client leases and the board without a PUT.
The base case runs one peer, one slot, two generations and two sessions; the
widened cases run one session, no linger and one wider bound: `identity-two-peers` (a table of one shared by two peers),
`identity-given-up` (one give-up of each GET's ended record), `identity-two-slots`, `identity-share-of-one` (two slots under a share of one), `identity-three-generations`, `identity-mismatch` (a
retry with another shape), `identity-stale-data` (DATA of a released upload)
and `identity-board` (two cores, four generations). The constant `GiveUps`
bounds how often the owner may give up the ended GET record of one wire
identity: once in `identity-given-up` and in the cases at its bounds, and never
in the others, whose searches the action therefore leaves as they were. The
owner has no such bound. The model holds no place, no fragment count and no
age, so which record the owner gives up is outside it. Witnesses reach a
refusal, `WrongOperation`, a conflict, an `UnknownOutcome`, a replay, a retry
after expiry, an `Unknown` resolved by a RESULT, a retained `Unknown`, shared
pressure between a GET and a PUT, a draining binding after replacement,
dropped stale DATA, a release naming a stale table generation, an unbound
GET record, an unbound PUT record, a successor bound beside an unbound
record, a superseded GET whose freed slot holds its generation and no row
(`IdNoSuperseded`), a GET's identity admitted again behind its give-up
(`IdNoSecondAdmission`), an orphan and a lease returned under an earlier core. Each control removes one identity
check and must violate its invariant: admission without the wire generation
or onto a busy slot, over the share or over the global or the per-peer PUT
cap, a supersession that keeps the binding of the GET it ends, the give-up
of a PUT's record and of a record that has not ended, a release
without the table generation or without the handle, a replay after expiry,
across operations, of a generation other than the watermark's or of an
earlier session's retry, a RESULT for a request whose session was replaced,
a reply
without the peer, the generation or the epoch, and a lease credited without
its core or its generation. `admit-over-share` runs at the bounds of
`identity-share-of-one`, its passing baseline, which completes its search
there. `admit-over-put-cap` admits a PUT that would bring the live PUT
records past `PutCap` and must violate `PutCaps`; it runs at the bounds of
`identity-put-caps`, its passing baseline, where the global cap binds: one
peer's PUT fills it while the other peer still has room under its own cap.
`admit-over-peer-put-cap` admits a PUT
that would bring a peer's PUT records past `PeerPutCap` and must violate
`PutCaps` too; it runs at the bounds of `identity-peer-put-cap`, its passing
baseline, where the per-peer cap alone binds. `replay-without-watermark` lets
`Replay` answer a retry of a generation other than the slot's watermark from
the slot's current row, a GET row or a PUT row, so a stray retry of an
identity the owner never admitted gets a RESULT and must violate
`ResultHasAdmission`; it runs at the bounds of `identity`, its passing
baseline. The RESULT it sends names a generation the owner admitted under no
epoch, so the case tests the conjunct's generation alone. Two more controls
at the same bounds test its epoch: each sends a RESULT under an epoch other
than the admission's.
`replay-without-epoch` lets `Answers` take a retry of an earlier session, so
a stray retry sent before a replacement gets a RESULT under its own epoch for
an identity the owner admitted under the next one. `result-after-replacement`
lets `End` retain a row and send a RESULT for a request whose session was
replaced, under the new epoch. Row epochs are defensive in the model as in
production: session retirement clears the rows, so a row of another epoch is
never routed. The clock runs to `Linger + 1` and on while a retained row is
current, so every row reaches its expiry before `Done`.

PUT admission also requires room under the PUT caps, which correspond to the
owner's `put.puts` and `put.peer_puts`; `Table` corresponds to
`request_slots`, and `Share` to `peer_requests` with the owner's
`common_gets`. The base configuration sets each cap to
the table or the share, where admission depends on `Table` and `Share` alone.
The model admits any `PutCap` and `PeerPutCap` combination, a superset of the
owner's `peers * peer_puts <= puts`, so it also explores the global cap
binding while a peer's own cap has room; the owner reaches the global cap
only through every peer at its own cap. `Headroom` states the GET reserves of
one the owner's start requires: PUT records leave at least one table handle
and one slot of each peer's share, so a fresh GET finds room whenever no
other GET holds it. `identity-put-caps` checks it at `Table = 2, Share = 2,
PutCap = 1, PeerPutCap = 1` over two peers of one wire slot each, one session
and no linger, where the global cap binds, and `identity-put-cap-at-table`
sets `PutCap = Table` there and must violate `Headroom`.
`identity-peer-put-cap` checks it over one peer of two wire slots at
`Table = 3, Share = 2, PutCap = 2, PeerPutCap = 1`, where the per-peer cap
alone binds, and `identity-peer-put-cap-at-share` sets `PeerPutCap = Share`
there and must violate `Headroom`. The witnesses `IdNoCappedPut` and
`IdNoPeerCappedPut` reach a PUT refused by the global and by the per-peer cap
while the table and share have room, and `IdNoReservedGet` reaches a peer at
its PUT cap whose GET fills both its share and the table. `IdNoSharedPressure`
counts a PUT that a held GET keeps out of a full share or table;
`identity-cap-without-pressure` holds it at `Table = 3, Share = 3, PutCap = 3,
PeerPutCap = 1` over one peer of three wire slots, where a peer holding a GET
and a PUT has room and the per-peer cap alone refuses its next PUT. The checks cover
safety over every interleaving the actions allow, fair or unfair; a request
ends, releases and fails only through the model's actions, so a PUT record
keeps its charge across `End` and `Replace` until `Release`. The cases with
binding caps run one session; the Rust replacement tests cover a binding cap
across `Replace`.

## Recovery envelope

[Recovery.tla](Recovery.tla) models one key's records across a process
death and its recovery. Seven components stay separate: the volatile
incarnation (bindings, queued writes, replay position and the extents it
reused after recovery), the persistent media, published roots and the
issuer's last generation, the old process's outstanding writes, the
observation of each recovery-safe exclusion's acknowledgment, the protected
exclusions, the freshness state (the invalidation feed and its floor, the
highest observed acknowledged cursor) and the protected extents. A ghost map
records each generation's label, issue count and invalidation cursor and
decides nothing; the model's generation is the record generation.

`Crash` resets the volatile state, moves its queued writes to the old
process and keeps every other component and the ghost map unchanged. Each
old write then lands as one whole unit of its own record or never lands.
`Replay` advances the replay position; `Recover` binds a label only once
replay reached the floor, to a durable published root that no exclusion and
no replayed invalidation names, and ends `Recovered` or `Withheld`; the recovered incarnation then
fills and reuses free extents under the issuer it persisted, and issuing
past the last generation ends `Exhausted`. Each terminal is witnessed.
`Replacement` is the hypothesis under which a label's successor root may
publish once its predecessors are excluded; `Fence` enables a persistence
fence that makes every queued write of the running incarnation durable at
once. Both are constants:
`recovery-replacement` and `recovery-fence` exhaust the model with each on,
and `recovery-two-invalidations` exhausts it with a feed of two
invalidations. The catalog credits the default and two-invalidation
configurations; `recovery-replacement`, `recovery-fence`, `NoVisibleSuccessor`,
`successor-before-exclusion`, `ack-before-exclusion`, `NoReleasedProtection`
and `reuse-protected-extent` run as checked cases
without catalog credit, since they rest on the replacement and
exclusion decisions and the qualified persistence profile. In the unmutated
model, `XBeforeV` has an instance under the replacement configuration alone;
the default, the two-invalidation and the fence configurations check it
vacuously (no bound label with a different published root is reachable there,
as a probe showed); the positive run `recovery-replacement` reaches the
conjunct and passes `Safety`; the witness `NoVisibleSuccessor` fails its own witness
property while `Safety` is checked. These two and `successor-before-exclusion`
run without catalog credit until the replacement decision is accepted. Two
mutations are checked against `XBeforeV`: `successor-before-exclusion` under
the replacement configuration and `recover-unpublished-successor` under the
default one, which the catalog credits. The second makes the change of
`recover-unpublished`: it removes the publication filter of `Recover` and keeps
the floor, replay and uniqueness checks. Its counterexample ends at `Recover`:
two records of one label land, the first publishes and is invalidated live, and
`Replay` moves the cursor to 1. `Recover` then skips the first record and binds
the second, unpublished one, the sole eligible record of the label, while the
first's root is published and not excluded. So a credited case shows that
`XBeforeV` can fail, and no credited positive run reaches a state that it constrains.
Exhausting the generations halts the owner with its queued writes still queued.

Three abstractions bound what the freshness, issue and reuse checks claim.
A client observes an acknowledgment only while the incarnation that sent it
lives: a response still in a dead incarnation's link is emission only, so
the floor stands fixed at the crash. The issuer's durable write of its last
generation is atomic with the issue. The recovered incarnation reuses an
extent only once the dead incarnation's outstanding writes are proven
stopped, after which none of them lands. Behind a takeover of a lost host the
step in that proof's place is the detach of that host's instance, which the zone
loop sends or finds done and two settled listings confirm ahead of the
takeover's write, or the takeover's preempt where a late attach request brings
the host back, an assumption (FENCE-EXCLUSION, with END-foreign beside it) that
[the decision on the reuse](../docs/decisions/2027-01-01-0455-reuse-behind-a-takeover.md)
names with its model. `Free`'s outstanding-write conjunct
stands for that proof by reading the old process's queue, so the model lets
the recovered incarnation reuse any extent no old write still targets. That
admits every reuse production performs after the proof, and
`UnknownIneligible` with its `reuse-beside-old-work` and `fill-beside-old-work`
controls checks that a late landing on a reused or refilled extent is the
hazard the proof removes; the proof,
abstracted here, is what classifies those extents as ineligible. Within the
model's bounds every binding names an admissible root, so `Free`'s admissible-root
conjunct covers its binding conjunct; `reuse-admissible-extent` drops the
root conjunct alone, and the catalog credits that proof.

Recovery assumes these Lifecycle invariants, which it abstracts to one
record per extent: `PublishedComplete` and `HeaderLast` (a root publishes
only after its record is written), `WriteCustody` (an ended fill holds no
outstanding write, so a death leaves exactly the queued writes to the old
process) and `SuccessorIsolated` (a late terminal reaches only its own
write, so late work keeps its identity).

| Invariant | Guarantee |
|---|---|
| `XBeforeV` | A successor is visible only after every other root of its label is excluded. |
| `AckAfterX` | An exclusion's acknowledgment is emitted only after the exclusion holds. |
| `AdmissionNeedsEvidence` | A binding names a record durable on the media. |
| `RecoveredNeedsReplay` | A recovered binding needs replay at or past the floor. |
| `ReplayHonored` | A recovered binding names no record whose invalidation the replay covered, acknowledged or not. |
| `AdmitAuthorized` | A binding names a published root. |
| `ServeFresh` | After a crash no binding names a record whose invalidation's acknowledgment was observed; the ghost cursor, read apart from the feed recovery replays, is the evidence. |
| `ReuseTwoProofs` | An admissible root keeps its record, and a reused extent holds none. |
| `GenerationNeverReissued` | No generation is issued twice, and every queued, outstanding or published record carries a generation issued to its own label and stands or lands in one place. |
| `LateWorkKeepsIdentity` | Every record on the media, late work included, carries its own label's generation. |
| `UnknownIneligible` | A reused extent, or one the recovered incarnation's queued write targets, is one no outstanding old write may still land on. |
| `ExcludedStayOut` | A binding names no excluded or acknowledged-excluded record. |
| `LiveAckIsNotExclusion` | Every exclusion rests on a recovery-safe request; a live invalidation adds none. |
| `LiveBindingFresh` | While the incarnation runs, no binding names an invalidated record. |
| `ExhaustionIsTyped` | The run ends `Exhausted` only once every generation is issued. |
| `ProtectedUntilObserved` | An excluded root keeps its record until its acknowledgment is observed; protection holds the extent and only the observation releases it. |

`Recovery.cfg` checks `TypeOK` and then `Safety`, which conjoins them and the
six of [the reopen mode](#reopening-one-device). The
default configuration runs one key with two labels over two extents, three
generations and a feed holding one invalidation, and
`recovery-two-invalidations` widens the feed to two, with deadlock checking
on and no constraint; `Finished` is the terminal stutter
once no old work remains. One key suffices because the envelope's
components never relate records of different keys, so a second key adds
states without a new interleaving of any invariant, an assumption the
model states rather than checks; the bound is declared here and in the
catalog records. The model covers one crash, taken while the incarnation
runs. [RecoveryMC.tla](RecoveryMC.tla) holds inverted-invariant witnesses
of the terminals and of the states the invariants constrain, and each
invariant has a unique-anchor mutation in the recovery case catalog; a mutation case checks `TypeOK` and its named
invariant, so another invariant a mutation also breaks goes unreported
there (`crash-clears-exclusions` also breaks `AckAfterX`). `ServeFresh` has a
second mutation, `feed-trims-acknowledged`, in which `FreshAck` drops the
acknowledged entries from the feed: recovery then binds the invalidated
record, and the ghost cursor catches it where the feed cannot.
`AdmitAuthorized` has a second mutation, `recover-late-landing`, in which
`Recover` takes every unexcluded durable record for published once a write of
the dead incarnation landed behind the crash: its counterexample holds
`OldLand` ahead of `Recover`, which binds an unpublished record. The model has
one initial state and no attempt counter `E`, so this case is its one analogue
of an outside write ahead of a decision: the write is `OldLand` and the
decision `Recover`. The case excludes a run with no old landing before
recovery: there the changed `Recover` binds what the model's binds. No old
landing before the crash is a separate condition, which every run meets, since
`old.q` is empty until `Crash`.
`ExcludedStayOut` has a second mutation, `exclude-keeps-binding`, in which
`Exclude` keeps the excluded root's binding: it breaks the first part, that
a bound root is not excluded, while `crash-clears-exclusions` breaks the
second, that a bound root's exclusion was not acknowledged. The case
declares `Exclude` as its counterexample's last step and fails before any
crash, though `exclusions-survive-the-crash`, the record that cites it,
speaks of a crash.

Each action of this mode has one row in
[the model links registry](../verification/models/links.json). A site row
names one or more cut sites of the closed site registry,
[`Site::name`](../crates/kestrike/src/sim/cut/identity.rs), by quoting each
site's name arm, which carries no digest, and names the production items that
perform the action's effect. For `PersistFence`, `FreshAck` and `OldLand`
the code has no item that performs the effect; their rows cite the nearest
items and their notes state the difference.
Every other action maps to a declared abstraction, whose text the row holds.
`bash scripts/tool.sh model-links check` holds each cited production item to
its recorded digest; [the Lifecycle section](#put-fill-and-read-lifecycle)
states what a pass shows. The table
gives each action the
positive cases that cover it, the witnesses of the states it serves and the
mutation of the invariant it serves:

| Action | Positive case | Witness of the state it serves | Related mutation |
|---|---|---|---|
| `Fill` | `recovery` | `NoFullIssue`, `NoRecoveredFill` | `issuer-forgets-at-crash`, `fill-beside-old-work` |
| `Exhaust` | `recovery` | `NoExhausted`, `NoRecoveredExhaustion` | `exhaust-early` |
| `Land` | `recovery` | `NoLiveBinding` | `publish-without-evidence` (its guard rests on `Land`) |
| `PersistFence` | `recovery-fence` | none: at these bounds it reaches no state `Land` does not | none |
| `Publish` | `recovery`, `recovery-replacement` | `NoLiveBinding`, `NoVisibleSuccessor` | `publish-without-evidence`, `successor-before-exclusion` |
| `RequestExclude` | `recovery` | `NoObservedExclusion` | `live-invalidation-excludes` |
| `Exclude` | `recovery` | `NoExclusionAcrossCrash` | `crash-clears-exclusions`, `exclude-keeps-binding` |
| `Ack` | `recovery` | `NoObservedExclusion` | `ack-before-exclusion` |
| `Observe` | `recovery` | `NoObservedExclusion` | `ack-before-exclusion` |
| `Lose` | `recovery` | `NoLostAcknowledgment` | `ack-before-exclusion` |
| `Unprotect` | `recovery` | `NoReleasedProtection` | `reuse-protected-extent` |
| `LiveInvalidate` | `recovery` | `NoLiveInvalidation` | `live-invalidation-excludes`, `live-invalidation-clears-other`, `feed-trims-acknowledged` |
| `FreshAck` | `recovery` | `NoRecoveryPastFloor` | `recover-below-floor`, `feed-trims-acknowledged` |
| `Crash` | `recovery` | `NoExclusionAcrossCrash` | `crash-clears-exclusions`, `issuer-forgets-at-crash` |
| `OldLand` | `recovery` | `NoLateLanding` | `late-write-relabelled`, `recover-late-landing` |
| `OldDrop` | `recovery` | `NoReuseBesideOldWork` | `reuse-beside-old-work` |
| `Replay` | `recovery` | `NoWithheldBelowFloor`, `NoInvalidationWithheld`, `NoReplayAboveFloor` | `recover-invalidated`, `recover-unobserved-invalidated` |
| `Recover` | `recovery` | `NoRecovered`, `NoWithheld` | `recover-unpublished`, `recover-unpublished-successor`, `recover-late-landing`, `recover-below-floor` |
| `Reuse` | `recovery` | `NoReuse` | `reuse-beside-old-work` |
| `Finished` | `recovery` | `NoWithheld`, `NoExhausted` | none |

Every case of this mode runs in the `pr` tier: the 45 cases take about a minute
and a half together with eight workers, the positive cases about 7 to 15
seconds each, far inside the lane's allowance.

### Replay against the storage's recovery

Five directed behaviors of this mode, 47 steps, replay in the job `workspace`
against the storage's recovery: two heap storages, one for each tenure, over one
simulated medium and one store in memory that holds the shard's coverage pages.
The module
[`recovery_replay_tests.rs`](../crates/kestrike/src/storage/recovery_replay_tests.rs)
holds the step map and what each compared value is read from. Two records hold
the claims with their bounds: `recovery-trace-correspondence` for the first three
behaviors, and `recovery-exclusion-and-redelivery-correspondence` for
`excludeAck` and `invalidateRedeliver`. The replay
refuses a behavior pinned to another text of `Recovery.tla`, so a changed model
fails it. Make the behaviors again before you move that digest: the replay
compares the digest alone, no lane checks that they were made, and a change of
the constants in `Recovery.cfg` goes unseen.

| Behavior | Steps |
|---|---|
| `recoverReuse` | `Fill(1,1)`, `Land`, `Publish`, `Crash`, `Replay`, `Recover`, `Reuse(2)` |
| `oldLand` | `Fill(1,1)`, `Land`, `Publish`, `Fill(2,2)`, `Crash`, `OldLand` of the second write, `Recover`, `Reuse(2)` |
| `oldDropRefill` | `Fill(1,1)`, `Fill(2,2)`, `Land` and `Publish` of the first, `Crash`, `OldDrop` of the second, `Replay`, `Recover`, `Fill(2,2)`, `Land` |
| `excludeAck` | `Fill(1,1)`, `Land`, `Publish`, `Fill(2,2)`, `Land`, `Publish`, then `RequestExclude`, `Exclude` and `Ack` of the second record, `Crash`, `Recover` |
| `invalidateRedeliver` | `Fill(1,1)`, `Land`, `Publish`, `Fill(2,2)`, `Land`, `Publish`, `LiveInvalidate(2)`, `FreshAck(1)`, `Crash`, `Replay`, `Recover` |

They take fourteen of the envelope's twenty actions. Six are left out: `Exhaust`,
which ends the owner's filling once every generation is issued; `PersistFence`, whose constant is off;
`Observe`, `Lose` and `Unprotect`, since the storage keeps no observation by a
client, and the extents that the model protects are not compared; and `Finished`.
Of the fourteen, `RequestExclude` and `FreshAck` make no call: a
request is the driver's mark, and no production item holds the floor.

The code and the model part at two places that the replay reads as follows, at the hold on reservations behind a warm load, which the driver ends by hand where a behavior reserves behind its recovery, and at the suffix log that a redelivery needs, which the driver opens by hand.

`Publish(r)` makes `r` a durable root in one step; `install` records a
publication in the suffix only once the tenure's suffix is required, and before
that a root is durable at the checkpoint that holds it. The driver's `Publish` is
therefore the publication together with its checkpoint, and no behavior dies
between the two. A death there binds the label in the model and not in the
code, which no property of the model covers; that `install` records nothing before the suffix is required, the row `Publish` of
`verification/models/links.json` states.

The driver hands that checkpoint to the second tenure in a shard record of its
own, with no read-back and no commit to a store, so the replay does not show that
a store names the checkpoint behind a death.

Between `Crash` and `Recover` the model's `vol.index` is empty; the warm load
publishes the restored bindings ahead of `begin_replay`, and `reserve` grants no
lease on a restored slot until readiness reads `Live`. A binding is compared as a
granted lease. In the record `warm-activation-commits-allocation-before-fills`,
a lookup of the restored key gives `Contended` before `Live`, and a read serves
its exact bytes at `Live`.

A warm load requires the tenure's suffix log, and until that log is open an
invalidation cannot remove a restored binding. A host opens the log only once
readiness reads `Live`, and it completes a replay with no event delivered. The
driver of `invalidateRedeliver` opens the log ahead of the redelivery, so that
behavior shows the storage's part under an open log and nothing of a host's
replay.

No lane makes the behaviors again. Each fixture under
`crates/kestrike/src/storage/recovery_replay_fixtures/` holds what a TLC built
from tlaplus commit `94d0c50`, which is older than the pinned jar's, printed in
one run made by hand of this module beside `Recovery.tla`, under the constants
of `Recovery.cfg`:

```tla
---------------------------- MODULE RecoveryRuns ----------------------------
(* Five directed behaviors of the recovery model. `at` counts the steps     *)
(* taken, and the n-th step of a specification is the n-th action of its    *)
(* recipe alone, so each specification has one path. The invariant of a     *)
(* specification fails at the last state of that path, and TLC's            *)
(* counterexample is the behavior.                                          *)
EXTENDS Recovery

VARIABLE at

Begin == Init /\ at = 0
Step(n) == at = n - 1 /\ at' = n
Record(l, g) == [l |-> l, g |-> g]
Queued(l, g, u) == [r |-> Record(l, g), u |-> u]

TakeFill(n, l, u) == Step(n) /\ Fill(l, u)
TakeLand(n, l, g, u) == Step(n) /\ Land(Queued(l, g, u))
TakePublish(n, l, g) == Step(n) /\ Publish(Record(l, g))
TakeCrash(n) == Step(n) /\ Crash
TakeOldLand(n, l, g, u) == Step(n) /\ OldLand(Queued(l, g, u))
TakeOldDrop(n, l, g, u) == Step(n) /\ OldDrop(Queued(l, g, u))
TakeReplay(n) == Step(n) /\ Replay
TakeRecover(n) == Step(n) /\ Recover
TakeReuse(n, u) == Step(n) /\ Reuse(u)
TakeRequestExclude(n, l, g) == Step(n) /\ RequestExclude(Record(l, g))
TakeExclude(n, l, g) == Step(n) /\ Exclude(Record(l, g))
TakeAck(n, l, g) == Step(n) /\ Ack(Record(l, g))
TakeLiveInvalidate(n, l) == Step(n) /\ LiveInvalidate(l)
TakeFreshAck(n, c) == Step(n) /\ FreshAck(c)

RecoverReuse ==
    \/ TakeFill(1, 1, 1) \/ TakeLand(2, 1, 1, 1) \/ TakePublish(3, 1, 1)
    \/ TakeCrash(4) \/ TakeReplay(5) \/ TakeRecover(6) \/ TakeReuse(7, 2)
RecoverReuseSpec == Begin /\ [][RecoverReuse]_<<vars, at>>
RecoverReuseEnds == at < 7

OldLandRun ==
    \/ TakeFill(1, 1, 1) \/ TakeLand(2, 1, 1, 1) \/ TakePublish(3, 1, 1)
    \/ TakeFill(4, 2, 2) \/ TakeCrash(5) \/ TakeOldLand(6, 2, 2, 2)
    \/ TakeRecover(7) \/ TakeReuse(8, 2)
OldLandSpec == Begin /\ [][OldLandRun]_<<vars, at>>
OldLandEnds == at < 8

OldDropRefill ==
    \/ TakeFill(1, 1, 1) \/ TakeFill(2, 2, 2) \/ TakeLand(3, 1, 1, 1)
    \/ TakePublish(4, 1, 1) \/ TakeCrash(5) \/ TakeOldDrop(6, 2, 2, 2)
    \/ TakeReplay(7) \/ TakeRecover(8) \/ TakeFill(9, 2, 2)
    \/ TakeLand(10, 2, 3, 2)
OldDropRefillSpec == Begin /\ [][OldDropRefill]_<<vars, at>>
OldDropRefillEnds == at < 10

ExcludeAck ==
    \/ TakeFill(1, 1, 1) \/ TakeLand(2, 1, 1, 1) \/ TakePublish(3, 1, 1)
    \/ TakeFill(4, 2, 2) \/ TakeLand(5, 2, 2, 2) \/ TakePublish(6, 2, 2)
    \/ TakeRequestExclude(7, 2, 2) \/ TakeExclude(8, 2, 2) \/ TakeAck(9, 2, 2)
    \/ TakeCrash(10) \/ TakeRecover(11)
ExcludeAckSpec == Begin /\ [][ExcludeAck]_<<vars, at>>
ExcludeAckEnds == at < 11

InvalidateRedeliver ==
    \/ TakeFill(1, 1, 1) \/ TakeLand(2, 1, 1, 1) \/ TakePublish(3, 1, 1)
    \/ TakeFill(4, 2, 2) \/ TakeLand(5, 2, 2, 2) \/ TakePublish(6, 2, 2)
    \/ TakeLiveInvalidate(7, 2) \/ TakeFreshAck(8, 1)
    \/ TakeCrash(9) \/ TakeReplay(10) \/ TakeRecover(11)
InvalidateRedeliverSpec == Begin /\ [][InvalidateRedeliver]_<<vars, at>>
InvalidateRedeliverEnds == at < 11
=============================================================================
```

A fixture's second line is TLC's dump of the counterexample, byte for byte, and
the first line, written around it, states the recipe, the step count and the
SHA-256 of `Recovery.tla`. To make one behavior again, `recoverReuse` here, run
in a new scratch directory that holds both modules, `Recovery.cfg` and the jar as `tla2tools.jar`:

```sh
sed '/^SPECIFICATION/,$d' Recovery.cfg > model.cfg
echo 'SPECIFICATION RecoverReuseSpec' >> model.cfg
echo 'INVARIANTS TypeOK Safety RecoverReuseEnds' >> model.cfg
java -cp tla2tools.jar tlc2.TLC -workers 1 -config model.cfg \
    -dumpTrace json behavior.json RecoveryRuns.tla
```

TLC ends with status 12 on the invariant `RecoverReuseEnds`, and two runs write
equal dumps.

## Reopening one device

The reopen mode of [Recovery.tla](Recovery.tla), which `ReopenMode` selects,
follows one single-reach owner. Each mode holds the other's variables fixed. At
`E = 0` the owner creates its local hold and enrolls before its bump. At
`E > 0` a restart first checks for a checkpoint under the hold. The fresh
confirmation or the restart bump must acknowledge an unnamed record before the
hold is released. The model keeps the hold, enrollment, label, root slots and
checkpoint name across stops. The volatile record basis and survey evidence are
fresh on each start.

An unanswered conditional write can take effect, leave the old value, or
settle later. The old value covers a request that did not land and one that
was never sent. A late request can commit only at its original version. A late bump can invalidate a new start's read, or a newer successful
write can make the late bump stale. `ReopenNoLateCommit` and
`ReopenNoLateRefusal` witness both orders. `ReopenNoThreeStops` witnesses
three stops followed by cold Live at the epoch bound.

An attempt can send several asks of one conditional write on one basis. A
throttled reply (`ThrottleWrite`) and a silent ask (`SilentWrite`) leave the
doubt of an unanswered write: the ask left the old value, committed, or can
settle later. The attempt then sends the same write again and reads nothing
between the two. It goes on where the store acknowledges an ask, and a
throttled ask can stand before that one (`ReopenNoAckBehindDoubt`). A failed
condition tells the caller that the record moved at the first ask alone. Behind
an uncertain ask it ends the attempt as unknown, since the record may hold the
attempt's own write. One ask follows a silent one, and its throttled reply ends
the attempt. Two copies of one basis can settle later, and the first to land
voids the other (`ReopenNoSecondCopy`). The number of asks behind throttled
replies has no bound in the model. A caller that asks fewer times, or that a
deadline ends, takes `LoseReply`, so its runs are runs of the model.

`AsksHoldOneWrite` checks that each uncertain ask of a basis carried the bytes
that the attempt still sends, one ID standing for the bytes.
`OneAskBehindSilence` checks that at most one ask follows a silent one.
`MovedByAnother` checks that a caller told that the record moved has no commit
of its own on that basis. `GoesOnByOwnWrite` checks that an attempt passes a
write only in the step that commits it on its basis. A confirm writes the
record's own bytes, so the record reads the same behind its commit and behind a
read. What tells the two apart is the version, which each commit moves: the
model holds no number for it and voids each late copy (`owed.valid`), and the
property asks for that. Where no late copy stands, a commit of a confirm and a
read of the unchanged record leave one state, so the property refuses an
attempt that goes on by a read on the runs that leave a late copy of that write
alone. The reread behind an unanswered confirm counts as standing at that
confirm. The first two restate the
guard of the step they read, so their controls are reachable counterexamples to
the weakened guards. This mode runs one process at a time and names no
session, so the reuse of an epoch behind a throttled bump is a case of
[the tenure model](../quint/README.md#a-further-ask-of-a-throttled-bump).

`Reopens` requires every reachable non-Live configuration to reach Live
under `FairSpec`. `AdmissionPath` checks entry to Live: a warm entry had a
verifying name and a cold entry had none. `NameKept` checks that no step
clears or changes a verifying name or a held one. With `Reopens`, the three
give the warm half: a name that verifies opens warm. `NamedBehindRelease` checks that no
checkpoint is named while the local hold stands. A droppable name is a
refusal eligible for the exact-version fallback drop. The attempt that drops
it exits; a later start takes the cold path. A pending label before the first
root write binds that write's format ID. A torn first root can leave no valid
root; a retry can format again. A whole root under the pending label carries
its ID into RESET. The host commits the pending label after both root writes
and before Live, since a named checkpoint under a label that is not committed
parks as another device.

Four weak fairness rules apply. `HealStore` is an environment premise: reply
loss can recur for any finite prefix before the store heals. The clock's
healing is a second one, and the model has no step for it: a load refused with
the cause `Clock` ends held and keeps its name, and each later start repeats
that until the clock gives a bound. A load refused as `Memory` with no cause
keeps its name as well, as every refusal with no cause does, and the model
covers no end of it. The unmutated `reopen-held-name-stays` starts with such a
name: each start bumps, meets the refusal and ends held, with no Live.

`Start` models a supervisor that retries each exited child after its backoff.
It takes every exit of the library as eligible for a next start. The tree's
owner program, `kestrike-owner`, starts fewer. A store request that ended
unknown or unavailable ends its run with status 9; its supervision then ends,
its unit does not restart it, and a person makes the next start. On a host
with no IOMMU, which its configuration lists as such, a killed run leaves the
mark of the boot, which refuses each start until a start's proofs lift it or
the host reboots. The model covers neither, so `Reopens` says nothing of that
program until such a start or reboot.

A device can hold two whole roots of two format IDs. Under a committed label that
names the ID of the higher root, the code takes the other root as stale and goes on
(`under` of `crates/kestrike/src/storage/recovery/root.rs`). `Inspect` forbids that:
it parks each start that sees an ID other than the record's. No step of the reopen
mode makes such a pair, so no result of the mode speaks for that start.

`Advance` models the usable child taking its next recovery step: acquisition
returns, polling and completions advance bootstrap, and the feed completes
any warm replay. `PollPark` models the two role reads of a scheduled parked
child; a same-role answer keeps it parked. Optional publication, a later
stop and a delayed CAS settling are not forced. The model has no time bound.

A diagnostic reread after an uncertain fresh confirmation ends the child
whether it returns or reads unavailable. The hold stays, and the next start
releases it behind its own acknowledged bump. A reread that finds a fault of
the record or the client parks. `reopen-safety` admits that park and a held
name, and checks safety alone. The successful liveness case assumes a stable
owner and device, a usable record and client, usable local records and
coverage, admitted root probes, enough attempt room, a warm load that verifies
or meets all drop guards, and qualified persistence. It does not cover
permanent failures or other park reasons.

### Cold survey and clear

The cold branch includes two root slots, three journal units and two survey
cells. The cells read disjoint parts of the bound interval and can complete
in either order. A failed or short terminal marks the entire range. A read can
also end with success over other bytes than the medium holds there (`CompleteRead`),
as the read of another range does: it marks what it returned. So a survey that
marks nothing is followed by a second one of the whole interval (`resurvey`), and
the first root waits for both. In the code two sweeps precede the roots of every
first format and cold RESET, and
`a_survey_read_that_reports_success_over_other_bytes_lets_no_reset_go_on_over_a_block_its_own_reader_takes`
of `crates/kestrike/src/storage/volume/format_clear_tests/survey_misread.rs` holds
the misread. One read fault is available, a failure or a misread, so the model
says nothing of two sweeps that miss the same claim. A clear
zeros a single contiguous marked run of at most two units. A failed terminal
can retry that span; an unanswered or stopped command can leave any subset
of its units zeroed. The journal tracks recognized claims at or above the
session floor that remain eligible across the modeled starts. It leaves
other bytes and the claim decoder abstract. Old device writes finish or are
fenced before the next survey.

`ClearWithinJournal` checks issued ranges. `ResetAfterSurvey` requires the
current incarnation's completed, clean second survey behind RESET, over a
journal that holds no claim. The
verification survey after clearing grants no such evidence. It ends the
attempt held if clean and refused on a failed or marked range. A new start
can survey clean. `OrderedReset` checks that both qualified terminals have
arrived in the chosen order before the cold volume opens. A whole root left
by a stop supplies no terminal to the next start. The cold-only witnesses cover
both completion orders with two reads outstanding, partial clearing at a
stop, both read-back outcomes and a later start's cold Open.

| Case | Outcome or broken rule |
|---|---|
| `reopen-live` | Joint safety and liveness, 1,270,874 distinct configurations |
| `reopen-safety` | Joint safety with the reread's fault and a held name, 1,283,450 distinct configurations |
| `reopen-held-name-stays` | The unmutated model with a held name. Repeated starts meet the same refusal and never reach Live. |
| `reopen-hold-until-named` | A stop leaves a named checkpoint under the hold. The restart parks as unconfirmed. |
| `reopen-names-under-hold` | With the same late release, the first checkpoint is named while the hold stands. |
| `reopen-torn-as-foreign` | An own torn first root under a pending label is judged foreign. The model's restart parks. The code's first-format guard would end each start held, so its process exits and repeats. |
| `reopen-fallback-keeps-name` | The refusal keeps the name. Repeated starts revisit the same fallback. |
| `reopen-drops-verifying-name` | A verifying name takes the fallback, which clears it. |
| `reopen-skips-label-commit` | A first format reaches Live with its label pending and names a checkpoint. The next start parks. |
| `reopen-confirm-reread-parks` | An acknowledged bump, a lost confirm reply and an unavailable reread park the child. It stays parked when the store heals. |
| `reopen-later-refusal-reads-moved` | A later ask's failed condition tells the caller that the record moved, behind a throttled ask of the same attempt that committed. |
| `reopen-third-ask-behind-silence` | The ask behind a silent one is answered throttled, and a third ask goes out. |
| `reopen-later-ask-encoded-anew` | The ask behind an uncertain one carries other bytes on the same basis. |
| `reopen-goes-on-by-a-read-between-asks` | The attempt reads the moved record between two asks and goes on with no acknowledged write. |
| `reopen-confirms-with-no-commit` | The attempt passes its confirm with the record's version as it was: a late copy of that confirm can still land. |
| `reopen-goes-on-by-the-reread-of-a-confirm` | The reread behind a lost confirm reply shows the record unchanged, and the attempt goes on by it. |
| `cold-reset`, `cold-reset-live` | Cold-only safety and liveness, 12,577 distinct configurations each |
| `cold-reset-verify-fault` | Cold-only safety with a forced verification read failure, 2,682 distinct configurations |
| `cold-reset-skips-second-survey` | The first root follows one survey that marked nothing. A misread hid a claim from it. |
| `cold-reset-skips-verification`, `cold-reset-skips-failing-verification` | The last clear enters RESET without a clean initial survey. In the forced case, the unchanged verification would end with a failed read. |
| `cold-reset-overruns-clear` | A clear starting at the last journal unit includes its neighbor. |
| `cold-reset-opens-after-one-root` | The cold volume opens with only the first slot acknowledged. |

The joint cases check three stops and the late copies of one write, two at most.
In `reopen-safety`, 558,782 of the configurations are those of the model with no
further ask. Of the others, 170,338 have an uncertain ask of the attempt's basis
out, 457,480 owe two copies behind an attempt that ended or went on, 92,310
stand behind such an attempt with one void copy owed or none, and in 4,540 the
caller was told that the record moved. The cold-only
cases check one stop and no store faults, from both first-format and RESET
entries. Each has one survey fault and one clear fault available. The
epoch is exact below four. Its final value represents four or more with a
fresh version basis on each successful bump. The model checks no attempt
exhaustion or numeric epoch reuse property. TLC explores the complete finite
graph, without symmetry or state constraints. The cold-only safety graph
reaches depth 61 because the survey issues, terminals and retries take
separate steps. The links register a source mapping, not trace conformance
or proof of the Rust, driver or medium.

## Device identity and generations

The identity mode of [Device.tla](Device.tla) models the device behind one
single-reach shard, which one host reaches: the `nvme` and `hdd` kinds. On `ebs` the identity is
the volume id at bind and attach, outside the model. The shard record holds
the generation, the label (none, pending or committed, with its format ID) and
a version that every record write raises. Two devices can stand under the one
device name; each holds two root slots, blank or carrying a format ID, and
the saved state written to it, tagged with the device and the generation of
the tenure that wrote it. `served` holds every state served, with
the device, the record's generation at the serve and the ID of the device's
highest valid root, the root the serve stands under.

The owner is one process. `Attach` takes the device under the name, and the
open then decides on the label and the roots. Under no label or a pending
one, two invalid roots lead to `Draw`, which records a freshly drawn ID
pending. Every generation of a run draws from the one pool of three IDs;
once the last is drawn, an open that needs a fresh ID has no `Draw` step and
ends by `Stop`, which is the model's bound and stands for no refusal of a
device. `Format` writes the pending ID to the two root slots one at a time, and
`Commit` commits the label, after which the tenure serves: `Save` writes state
tagged with its device and the record's generation, and `Serve` serves a
saved state of that device. `Resume` takes up
a pending label on a device with at least one valid root, every valid root
carrying the label's ID, and resets over the roots.
`Admit` serves under a committed label on a device whose roots carry the
label (`Carries`): at least one valid root with every valid root carrying
the label's ID, or one root of the label's ID beside a root of an ID drawn
earlier (`Outranks`).
`RefuseOther` ends the open held with `OtherDevice` for a valid root under no
label, a valid root of another ID under a pending label, or roots that do
not carry a committed label, and `RefuseBlank` ends it held with
`BlankDevice` for two blank slots under a committed label. A blank slot is
one of zeros alone there, as the code's rule reads it. `Stop` ends the
process at any step, so every cut of the enrollment is a state the next open
decides from. A stop ahead of an enrollment's first root may leave that
write with the device, and `LateFormat` lands it in the first slot at any
later step, also behind a later attach and behind the next enrollment's
roots; the write changes that slot alone and leaves the saved state as it
is. `Substitute` puts the other device, enrolled or blank, under
the name, and `Return` puts the first one back.

`Decide` is a decider's read of the record, and `Succeed` is the successor
write: the generation after the one read, with the label cleared, at the
exact version of that read. `Lose` is a decider that finds the record at
another version than its read and retains. The record's checkpoint and saved-state names, which
the successor write clears with the label, have no state of their own: the
model holds saved state on the devices alone. A tenure that is serving, or
enrolling with a root still to write, when the successor write commits runs
on as an old tenure, and its
steps behind that write are `OldFormat`, its next root, and `OldSave`, a
save on its own device under its own generation. Both stand for commands
the old tenure issued that land late, and they end at the attach of its
device, by the disable in the connect, or with a superseded
enrollment's second root. `PredecessorEnded` is the
provider's statement behind a successor write, that the predecessor's
processes have ended. The model reads it as a premise on serving, a constant
that `Device.cfg` sets true: an old tenure serves nothing, which disables `OldServe`,
an old tenure's serve of its device's saved state with the record at a later
generation. The loss-evidence constructors, record reads and generation wait belong to
[loss mode](#device-loss-evidence-and-the-generation-wait). `Done` is the
terminal stutter, an open held at the last generation; `Stop` and
`Attach` leave every state a successor, so deadlock checking passes with or
without it.

| Invariant | Guarantee |
|---|---|
| `ServedWhereWritten` | Every served state was written on the device that serves it and in the record's generation at the serve. Saved state stays on the device it was written to, so the generation is the half a step can break. |
| `ReplacementIsNewGeneration` | A generation serves only a device it enrolled, it enrolls at most one (`EnrollsOneDevice`), and the record never stands below a generation that enrolled a device (`RecordNotBelowEnrolled`). So another device is served only under another generation, and that generation is a higher one. |
| `SupersededNeverServed` | No blank device is served (`BlankNeverServed`), and no device is served under a highest valid root that carries an ID drawn in a lower generation than the record's at the serve (`LowerRootsNeverServed`). |

The three invariants are checked under the provider's statement: every serve in the checked
model is the owner's, under the record's generation at that serve. Where the
statement is false, the old owner serves until its next record read. The
model has no step for that read: an attach of the old tenure's own device
ends the tenure, and the model requires no such attach, so under the false
statement its stale serving has no bound in the model. The
case `provider-statement-false` shows one thing: with `OldServe`'s guard on
the statement removed, the old tenure's first serve violates
`ServedWhereWritten`. The case `device-old-serve` shows one thing: with the
statement false, `OldServe` is reachable and `TypeOK` holds.

`Device.cfg` checks `TypeOK` and `Safety` in identity mode, where the three
identity conjuncts apply. It uses two devices, generations 0 to 2, three
format IDs and two deciders, with
deadlock checking on and no constraint. `born` and `home` are ghost maps, the
generation each ID was drawn in and the devices each generation enrolled; the
length of `born` also numbers the next ID, and the invariants alone read its
entries and `home`. `home[g]` is the set of every device generation `g`
enrolled, so a second enrollment in one generation violates
`EnrollsOneDevice` at its `Commit`. `CommitAfterBothRoots` is an action
property outside `Safety`: the label commits only in a step that starts with
the second root of the owner's device carrying the pending ID and the first
root carrying that ID or an ID drawn earlier, which a late root leaves
there. `LabelRootNeverRefused` is an invariant outside `Safety`: an open
under a committed label ends held with `OtherDevice` only on a device that
holds no root of the label's ID, so a root that lands late beside the
label's root holds no open. The positive case checks both and, by name, the
four named parts of the invariants.

The model abstracts these things. A decider reads at any time, so a
successor write can follow any moment, one where the old tenure still
writes through `OldFormat` and `OldSave` included. The identity invariants
assume `PredecessorEnded`. In loss mode a parked open refusal can satisfy
the successor's evidence while an earlier attempt still holds a window.
A label write is one step with the read it rests on, and a superseded
enrollment cannot commit because the successor write ends it as the owner. Sessions are
outside the model, so `Resume` has no `StaleSession` refusal, and `Attach`
writes no record: the returning owner's bump, which races a decider on one
read version, has no step, and a decider whose read precedes an attach may
still commit. Two roots of different IDs are ordered by the order of their
draws, which stands for the `(generation, root sequence)` the code compares:
a root's generation is its writer's session, each tenure that writes a root
of an ID holds the label of that ID, and sessions rise from tenure to
tenure. The model reaches no tie and no root of a later ID beside a
committed label's root, so the code's refusal of both has no case here. A
root slot changes only by an enrollment's RESET root: a slot
that turns invalid or unreadable beside a valid one and an operator who clears
the root slots have no step, so a device enrolls at most once. A device has the
two nominal slots alone: the other root positions of the root area, whose roots
can end the code's open `FormatMismatch` or `OtherDevice`, have no state. An
owner that refuses its device parks in the code and is held in the model. `LateFormat`
lands an enrollment's first root alone: a second root that lands late
carries the ID its first root left, which a resumed enrollment writes
again. No measurement shows that a device lands a write behind a later
attach; the step states what the open decides where one does. A damaged slot has
no state: under a committed label and beside no valid root of its ID, a blank slot
of the model stands for a slot of zeros, and the code ends an open
`SlotUnreadable` at a slot of other bytes that holds no root. A process that
resumes with no open is left out: every tenure starts at `Attach`. Two
write-backs of a single-reach shard's record have no step: in
`failover/reconcile.rs`, the one ahead of a retirement (`retire_single`) and
the one ahead of a claim over a receipt that names the active volume (`claim`). Each raises the store's
version and changes no field, and each step of the model that raises the version
(`Draw`, `Commit` and `Succeed`) also changes the label or the generation.
The model check therefore covers no interleaving of either write with a
decider, an owner's label write or a parked successor write; `A1` and `W0` of
`quint/succession.qnt` are those writes.

The invariants are over served state, apart from `EnrollsOneDevice` and
`RecordNotBelowEnrolled`, which read the record and `home` and can fail
before any serve; this bounds what they require. A
RESET root removes the saved state its device held, so an enrollment over a
device with valid roots would serve nothing of a lower generation: with
`Draw`'s blank-device guard removed `Safety` still holds. The
`OtherDevice` refusal rests on the definition of `RefuseOther`; four
witnesses reach it, one under no label, one under a pending label, one
under a committed label and one on a device that holds saved state of a
lower generation, and a witness shows that a refusal is reachable,
not that every such open refuses. Each identity action of `Next` maps to
the code that performs it, or to a declared abstraction, in one row of
[the model links registry](../verification/models/links.json), under
`bash scripts/tool.sh model-links check`, which
[the Lifecycle section](#put-fill-and-read-lifecycle) describes with the limit
of what a pass shows. Nine actions are anchored: `Draw`, `Resume`, `Admit`,
`RefuseOther` and `RefuseBlank` to the label compare of the cold decision
(`decide_under`), the last three also to the compare ahead of a warm load
(`warm_gate_under`), `Admit` and `RefuseOther` to the pair both compares
read (`under`), and the two refusals to the rule both take under a
committed label (`unowned`); `Draw` and `Commit` to the two label writers; and
`Decide`, `Succeed` and `Lose` to the successor step, its rule and its
writer. The other twelve are abstractions, each with its reason in its row.
The
[unreached span report](#unreached-spans) reads three models and leaves this
one out.

`device` covers every identity action except `OldServe`, which the provider's
statement disables. `device-old-serve` completes with the statement false,
checks `TypeOK` alone and covers all identity actions, including `OldServe`. The witnesses in
[DeviceMC.tla](DeviceMC.tla) reach an `OtherDevice` refusal under a
pending label (last step `RefuseOther`) and one under a committed label
(`RefuseOther`), a `BlankDevice` refusal (`RefuseBlank`), two devices that
each served (`Serve`), a refused device that holds saved state of a lower
generation (`RefuseOther`), a label redrawn within one generation (`Draw`),
the last generation (`Succeed`) and, as violated action properties, an
`OtherDevice` refusal step that starts under no label (`RefuseOther`), a
decider that loses with the record one generation and one version past its
read, which is the loser of two deciders on one read version (`Lose`), and
an open under a committed label that takes a device with a root of another
ID, the root that landed late (`Admit`). Each
mutation removes one rule from its action and must violate its invariant or
action property; a mutation case checks `TypeOK` and its named property
alone. Each violation case, witness or mutation, declares in the `ends`
field of its case the action that takes its
counterexample's last step, and the runner and the judge refuse a
counterexample that ends with another action or with a header they cannot
read, as the suite's rule above states. The parentheses above give each witness's action,
and the table's last column gives each mutation's:

| Case | Rule removed | Violates | Last step |
|---|---|---|---|
| `open-skips-label-compare` | `Admit` serves under a committed label a device with a valid root, without comparing the roots' ID | `SupersededNeverServed` | `Serve` |
| `open-admits-blank-device` | `Admit` serves under a committed label a device with no valid root | `BlankNeverServed` | `Serve` |
| `open-refuses-late-root` | `Carries` reads a root of an ID drawn earlier beside the label's root as another device | `LabelRootNeverRefused` | `RefuseOther` |
| `successor-keeps-label` | `Succeed` keeps the label and its ID | `ReplacementIsNewGeneration` | `Serve` |
| `kept-label-serves-old-state` | the same mutation of `Succeed` | `ServedWhereWritten` | `Serve` |
| `successor-without-version` | `Succeed` drops the version condition | `RecordNotBelowEnrolled` | `Succeed` |
| `stale-successor-enrolls-twice` | the same mutation of `Succeed` | `EnrollsOneDevice` | `Commit` |
| `attach-keeps-old-tenure` | `Attach` leaves the old tenures on its device running | `LowerRootsNeverServed` | `Serve` |
| `provider-statement-false` | `OldServe` loses its guard on the provider's statement, so an old tenure serves behind the successor write | `ServedWhereWritten` | `OldServe` |
| `commit-after-one-root` | `Commit` follows the first RESET root | `CommitAfterBothRoots` | `Commit` |

The label compare, the cleared label and the version condition are the
model's three rules. The skipped compare cannot violate `BlankNeverServed`
and the admitted blank device cannot violate `LowerRootsNeverServed`, so
each of the two `Admit` mutations ends with a violation the other cannot reach.
A successor write without its version condition lets a decider with an old
read lower the record below a generation that enrolled a device, which is
the shorter trace, or clear the label of a generation that already enrolled
one, so that a second device enrolls under it; the two cases name the two
parts. The kept label breaks `ReplacementIsNewGeneration` through its first
clause alone, a served device its generation never enrolled. The kept label
runs twice: `kept-label-serves-old-state` is the case that violates
`ServedWhereWritten` through the owner's `Admit` and `Serve` with the
provider's statement true, and `provider-statement-false` reaches that
invariant through `OldServe` alone. With
the old tenures of an attached device left running, a superseded enrollment
writes both its roots over the next generation's, and the device is served
under a root of the lower generation. Without the root that landed late in
`Carries`, the open of the device the label records ends held with
`OtherDevice` once a stopped enrollment's first root lands beside the
label's root.

The twenty-two identity cases run in the `pr` tier. The registry pins
6,742,292 distinct states for `device` and 10,275,956 for `device-old-serve`.

## Device loss evidence and the generation wait

`LossMode` in [Device.tla](Device.tla) checks the generation change at the
receipt, record-window and restart boundaries. Its shard CAS installs a higher
generation on a second device at the read version and clears the label.
Identity mode takes `PredecessorEnded` as a premise about serving. Loss mode
retains the old process and checks when it can hold a window. Each mode
holds the other's variables fixed. The identity cases still check root slots
and saved bytes, with their original bounds and link rows.

`StartOld` abstracts an acknowledged bump and root open. The original device
can serve. Opening the other device produces a parked refusal and can leave a
former process on the original device alive. `LabelOld` commits the running
attempt's label in a step of its own, so a later attempt can also be refused
while the label is not committed. That step folds a pending label into none,
since evidence reads only whether the label is committed. `SealReport` retains
one parked entry and a health class. `ListInstance` independently retains one
listing of the named instance. Either sample can outlive the observation it
holds. A committed label requires a park dwell of `Dwell` ticks. Without one,
evidence asks for no dwell. On Attached reach, an open refusal needs clear
health or the complete failed judgment, and a termination needs the complete
failed judgment. Instance reach uses the same rules without the health checks.
An unread observation supplies neither positive fact. The safety invariants
check what follows from a commit. The loss model leaves validation of the
live-listing, dwell and health admission rules to the Kani harness
`a_single_reach_generation_follows_only_its_two_evidence_forms` and the Rust
cases of `single-reach-generation-rule-closed-evidence`.

`ClaimOpened` checks the parked attempt against the current attempt. The model
folds `OtherDevice` and the `BlankDevice` refusal under a committed label into
one refused result, and fixes the other fields of the owner and the report to
match. `ClaimInstance` accepts only a positive termination of the named
instance. Both claims produce a created receipt carrying the judged mark.
Provisioning, correlation holds, and writes of the volume and receipt records
are summarized by that step. Each decider checks the mark against the shard
record it read. The later CAS checks the version of that read and leaves the
former process unchanged. The model combines the reads and omits version
changes that leave the mark untouched.

The CAS leaves a former process's window alone. Its outstanding read can
return a matching snapshot from its send, a nonmatching record, or an unread
result. An old naming reply can open a lapsed window, with a deadline measured
from the send and never from delivery. The model omits the old read cadence
and the last-close guard on a later renewal after an unread result. These
omissions allow more old windows. The observed store value still has to name
the old attempt, and an explicitly nonmatching reply withdraws it.

The new process bumps and snapshots the label, then crosses the fence. With
no label it records a close three ticks ahead and needs a naming read sent
strictly after that close. The root probes need that open window. The model
summarizes their `Unformatted` result as the precondition of `WritePending` and
summarizes the completed format as the next label write. A stop discards the
local close, window and outstanding read; the next start reads the durable
label. A pending or committed label records that an earlier attempt completed the
wait, so a restart with either label skips it. The model checks the window at
`WritePending` as a proxy for the earlier probes; the label writer itself has
no window check. The model also requires an open window at `AckNew`. The
product can acknowledge an in-flight page in `Serving` after its window ends,
so that completion order stays outside the acknowledgment check here.

| Safety invariant | Control that breaks it, or basis |
|---|---|
| `OpenedEndsRefusedAttempt` | An opened-evidence commit leaves no process of the attempt current at the commit. `loss-uses-earlier-park` judges an earlier park; `loss-ignores-receipt-mark` reads a stale receipt. Both permit a commit with the current process still present. |
| `InstanceEndsFormer` | An instance-evidence commit has terminated power and no former process. `loss-takes-stopped-instance` permits a commit while the instance is only stopped. |
| `SuccessorMatchesReceipt` | The write displaces the tenure named by the receipt. `loss-successor-without-version` commits from a formerly valid read after the record advances. |
| `OldWindowsUsePrecommitSends` | An old window after commit uses a naming read sent before the commit. `loss-names-old-after-commit` accepts a matching attempt number from the new generation. |
| `NoConcurrentWindows` | Only one owner can admit at a time. `loss-crosses-without-wait` opens the new window while the old window is still open. `loss-crosses-without-wait-dwelled` does so at the two-tick dwell, behind a refusal under a label that is not committed. |
| `AckAfterOldWindows` | `loss-writes-pending-before-wait` writes the pending label before a window opens. A restart skips the wait and acknowledges while the old window can still admit. |

The reach cases commit on either evidence form, leave an old window open at
commit, reopen one on a delayed pre-commit read, retain the second decider's
read across the first commit, and acknowledge after two stops with a pending
label at the last restart. They use Attached reach and a one-tick dwell. The
safety searches use Instance reach, which includes every Attached schedule
since it drops only health guards, and the safety invariants do not read
health. A report there holds one health class, since no rule reads it.
`device-loss-instance` uses a one-tick dwell. At that dwell an old window can
survive the commit, and the wait carries admission exclusion and
acknowledgment ordering. `device-loss-dwelled` makes the dwell equal to the
two-tick window and also checks that no old window stands or opens after a
commit under a committed label. There the evidence already excludes old
windows, and the wait is a precaution. Without a committed label the evidence
asks for no dwell, an old window can stand after the commit at any configured
dwell, and the wait alone keeps the two windows apart. The model reads an open
window as admission. In the product a client request also needs `Serving`,
which an owner reaches only behind its committed label, so an overlap there
admits root probes and RESET roots of the old device and no request. The
configured park dwell defaults to 300 seconds and single-reach starts cap the
serving window at 10 seconds. Validation also accepts positive dwells below
that ceiling. The registry pins 2,727,918 distinct states for the one-tick
dwell and 2,251,250 for the two-tick dwell. The action rows in
[the link registry](../verification/models/links.json) map transitions to code
or state their abstractions. The obligation record is
`device-loss-evidence-and-generation-wait`.

Both safety cases exhaust the bounded schedules: two devices, generations 1
and 2, two deciders, attempts 0 to 3, one sealed report and one listing in
flight, one outstanding naming read per running process, and up to two
new-owner stops. The clock runs from tick 0 through 5, with a two-tick window
and a three-tick wait. An unlabeled restart crossing at tick 2 or later cannot
finish another full wait and acknowledge within that horizon. The new owner's
earliest window opens at tick 4 with its deadline at tick 6, so none reaches
its deadline and the searches show nothing of a new owner whose window lapses.
The initial roots are an unbumped record and a committed record with a live
old window. The shared counter represents true time: the old window's longest
duration must be less than the new wait's shortest duration, including
clock-rate and pause effects. Store reads and CAS obey linearizability. The
model assumes the observations describe their named subjects, a stop or a
termination ends the old process, termination is final, and the replacement
volume is created and attached for the receipt. Every attempt uses one
instance identity, including the unique attachment before the first bump. An
earlier attempt on a different instance falls outside these bounds, as do
coverage page contents, completion of earlier work, real clock behavior and
correspondence to Rust.

## Loss flip and its fence

[LossFence.tla](LossFence.tla) models the loss flip of one shard from its
displaced active volume to its verified spare, behind the loss fence of
every zone reconciler (`failover/zone_loop/reclaim.rs` and
`failover/zone_loop/replace.rs`, over `failover/reconcile.rs`). The shard
record, the replacement receipt and the displaced volume's record take
exact-version writes. The model holds no version numbers: each reader keeps
whether its read is still current, and a committed write of a record makes
every other read of it stale, which is the one comparison an exact write
makes. The displaced owner's entry is bound on the displaced record and its
instance starts detached; its one relisting stands for an attachment the
fence must detach.

Each loop's survey takes steps of its own. `Look` stamps the last survey's
detach request, whose return is this survey's time, and keeps the survey's
listing of the displaced volume (`lst`), any instance of which drops the
first listing; a survey that reads the receipt held ends its step there and
leaves the hold's barrier to the tick's post-pass (`Post`,
`ZoneLoop::held_barriers`). A step that reaches the fence reads the witness:
`Witness` reads the shard record, the receipt and the displaced record's
bound entries (`Reconciler::witness`) and keeps them as the fence's stored
witness. A witness that differs from the fence's in a read drops the first
listing, and one whose shard read moved also raises the fence's settle
origin to the survey's time plus a tick, the origin a fence made at that
survey takes, ahead of the barrier a stamped return owes
(`ZoneLoop::fence_read`). A fence made fresh takes its making survey's time
plus a tick as its origin, as the loop's start floor does (`Floor`, one
tick). A wait ahead of the fence reads no witness. `Wait` restages a fence
in the unconfirmed wait (`ZoneLoop::fence_restaged`) and writes the barrier
where the survey's listing shows an instance its bound entries hold
(`ZoneLoop::barred`): over the fence's stored witness, or over a witness
read again where a write since that witness refuses it (`Again`), or over a
witness read for the barrier alone where the loop holds no fence (`Seen`);
`Ahead` is a wait of the step ahead of its fence for the spare's state or
its host's (`ZoneLoop::ahead_of_fence`), on the evidence the step admits or
the evidence the loop's own detach keeps, which writes the same barrier,
takes no fence and raises `Fence` at once behind the loop's own detach and,
whether or not the loop holds a fence, past the loss stage's bound
(`StageAlarm`, `ZoneLoop::stage_past`); `Bare` is a return of the step
behind the named spare that writes no barrier, whose barrier the tick's
post-pass writes (`Post`, `ZoneLoop::unplanned_barriers`), and which raises
`Fence` at once behind the loop's own detach and past the loss stage's bound
(`ZoneLoop::stage_bound`). Each barrier is an attempt. Its shard write-back
commits. Or it is refused at a moved version (`Rebar`), or a hold refuses the
witness it would read (`Withheld`), and the step reads the shard record alone
and writes it back at that read, once and with no retry (`Rewrite`,
`Reconciler::hold_barrier`), and ends. Or it fails or stays unknown at the
store, and counts as no write. Behind `Witness`, `Bar` writes the barrier owed
behind a stamped return; `Listed` lists the volume fresh and, where an instance
the witness binds shows, leaves the barrier to `Detach`, which writes it (the
shard record and then the receipt written back unchanged at the witness's
reads) and, behind its acknowledged write-backs over bound instances alone,
ends the entries its batch names by one exact-version write of the displaced
record at the witness's read (`Reconciler::end_named`), which turns every
other read of that record stale and which a bound entry behind the witness
refuses, and leaves the detach requests to `Send`, one bound instance a
request, with the
reread of the receipt and the shard record (`Reread`,
`Reconciler::barred_stands`) ahead of each later request of the batch, where
the code rereads ahead of the first as well; `Foreign` alarms a listing of
instances the witness binds no entry for; `Keep` keeps a clean listing taken a
settle period behind the origin as the first; and `Flip`, at a second clean
listing a settle period behind the first, checks the witness's reads
(`Reconciler::flip_to`), writes the displaced record (the mark) and sends
the shard commit at the witness's shard read. `Land` applies a commit in
flight: at once, or after any interleaving, as the store applies a parked
write, and it refuses a stale condition. A binder
(`Reconciler::record_standby`) reads the displaced record and the shard
record (`BRead`), adds its standby's bound entry by an exact-version volume
write (`BWrite`) and writes the shard record back at its read (`BBack`); the
attach step behind the recorded entry admits the attach at its read of the
shard record (`BAdmit`, `ZoneLoop::attach`), and the provider's attach takes
effect at any step up to a settle period behind that admission, a flip
committed ahead of it or not (`BLand`). `End` is a peer's end of a live
entry, one exact-version volume write. A loop whose survey reads the named
spare's attaching host lost (`SpareLost`, apart from what the other loops
read) abandons the attempt (`Abandon`, `ZoneLoop::abandon` behind
`spare_host_lost`): the spare's retirement and the receipt's next attempt
write the shard record and the receipt, every read of either turns stale, a
commit in flight among them, every fence of the earlier attempt ends with
its first listing, its origin, its bound and its loop's memory of a detach,
every loop's count of the loss stage starts again, and the next attempt's
spare stands on a live host behind a fence of its own. A held receipt or a
committed flip refuses the abandon. A hold is two writes, the receipt
written held (`Hold`, `Reconciler::latch`) and behind it the shard record
written back at a read of its own (`HoldBack`, HOLD-BARRIER,
`Reconciler::bar_hold`). The environment's steps are `Relist`, `Leave`
(a requested detach takes effect), `Evidence` (the loss evidence turns),
`Restart`, `SpareLost`, `Elapse` (a fence's bound passes), `Age` (a loop's
loss-stage bound passes, `FENCE_PERIODS` settle periods from its first
survey of the stage, whether or not it holds a fence;
`ZoneLoop::keep_stages`) and `Tick`, which advances the survey clock once
every loop has surveyed in the tick. A detach request can start in the tick
behind its barrier's and no later. Where a case allows it (`Stalls`), a
fence step can outlast its tick between its witness's read and its barrier,
and reads the clock at its own survey's time.

| Invariant | Guarantee |
|---|---|
| `FlipUnreachable` | No flip commits while the displaced owner can reach its volume: once the flip commits, every host attached to the displaced volume is a relisting that no listing showed before the commit with a committed write of the shard record behind it. The relisting window of a listing ends at the next write of the shard record known to have committed, whichever writer commits it. |
| `BinderOrFlip` | A binder and a flip that read one shard version never both commit: the flip commits at the binder's read only where the binder's write-back refuses and it sends no attach request. |
| `FlipBehindDetaches` | The committed flip's first clean listing stands at least a settle period behind the start of every detach request any loop sent, and its second a settle period behind the first. A request starts in its barrier's tick or the next. No bound holds from a request's start to its effect at the provider. `loss-fence` checks it with the loss evidence confirmed and `loss-fence-turning` with it turning, where a loop behind its own detach reads the evidence that detach keeps and waits ahead of its fence. |
| `DetachUnheld` | No detach goes out behind a barrier whose receipt write-back read the receipt held, and no later request of a batch behind a reread that read it held. |
| `FlipOfAttempt` | The receipt's attempt fences the abandoned spare: the committed flip is one of the attempt the receipt stands at. |
| `FlipOnLive` | The flip names only a spare whose host its loop's survey read live. |

`BatchEndsEntries` is an action property: the step that lets a batch's first
request out leaves no read of the displaced record current, so a standby's
entry at a read ahead of the batch's end is refused (`BWrite`). The code
makes that write so that a takeover's mark and a batch's end cannot both
commit on one read of the displaced record; the model holds no takeover, and
its one other reader of that record is the binder. `loss-fence-stalled`
checks the property beside `Safety`, and `batch-without-its-end` breaks it.

`own` is each loop's memory of a detach it sent for the fence: behind it the
loop reads the loss evidence that detach keeps (`ZoneLoop::loss_kept`) and
takes no unconfirmed wait, and a restart ends it.

`AlarmAtBound` is the liveness property: while the fence's stage stands in
the store, a loop raises `Fence`, or the stage ends by the flip or a hold.
`FairSpec` gives weak fairness to the start and the rest of every loop's
survey, to `Elapse`, `Age`, `Tick`, `BAdmit` and `BLand`; the loss evidence, the
provider, the store's commits, holds and restarts take none, so the
property holds while the loss evidence turns at every survey and a commit
stays parked for good.

`LossFence.cfg` checks `TypeOK` and `Safety`, which conjoins the six
invariants, over two loops, a binder, one hold, one relisting, one restart
and one abandon (`Abandons`), with a settle period of one tick, a fresh
fence's floor of one tick, the clock to tick 3 and deadlock checking on; a
step can wait or return ahead of the fence for the spare (`Aheads`), the
loss stays confirmed, no bound passes, no peer ends an entry and every step
ends within its tick, but for its detach requests, which can start in the
tick behind their barrier's (`Tick`). `loss-fence-stalled` lets a fence step
of either loop outlast its tick, with no restart, no abandon and no wait
ahead of the fence (`LOSS_FENCE_STALLED`), and checks `BatchEndsEntries`
beside `Safety`. `loss-fence-late` lets a step
outlast it ahead of its witness's read as well (`Lates`), holds each new origin
pending (`Pends`) and runs the clock to tick 4, with no binder, no abandon and
no wait ahead of the fence (`LOSS_FENCE_LATE`); it also checks
`LfNoFlipBehindLateWitness`, which holds at that bound. `loss-fence-turning` checks the
same bounds with the loss evidence turning (`LOSS_FENCE_TURNING`), the
configuration under which the model's earlier origin on a moved read, that
survey's time, violates `FlipBehindDetaches` in 27 states. The liveness pair
and `LfNoRestartedAlarm` take one loop at a settle period and a floor of
zero ticks, with no binder, a step that can wait or return ahead of the
fence, the loss evidence turning, the bounds passing and a peer's end
(`LOSS_FENCE_LIVE` in `crates/kestrike-tools/src/tla_check/loss_fence.rs`).
The clock stays at its last tick, and surveys go on there.

The two loops are model values, and the statement `SYMMETRY LoopSymmetry` of
`LossFence.cfg` names the symmetric set: `LoopSymmetry` in
[LossFenceMC.tla](LossFenceMC.tla), the permutations of `Loops`. TLC then
checks one state of each class of states that differ by an exchange of the
loops. The reduction is sound for an invariant and for an action property,
since the loops are interchangeable in every expression the search reads.
`Init`, `Next`, each invariant and each witness take a loop from a quantifier
over `Loops`, use it as the index of a function over `Loops`, and test only
whether it is another loop, a member of a set of loops, or the writer, which
is `None` where no loop writes. No variable holds a loop, no expression orders
loops or computes with one, and none takes one by `CHOOSE`. So an exchange of
the loops turns each run into a run, and a run breaks an invariant or a
witness where its exchange does. `loss-fence`, `loss-fence-turning` and
`loss-fence-stalled` run with the symmetry, and so do the witnesses and the
controls over their settings, since the judge holds a control to a passing
case of the same symmetry. A symmetry reduction can hide a failure of
liveness, a cycle that the merged states no longer show, so `loss-fence-live`
and the two temporal controls run without it. So do `LfNoRestartedAlarm`,
which has one loop, and `loss-fence-late` with its control, whose graph is
small. A count of a case with the symmetry is a count of classes of states:
76,823,846 for `loss-fence`, 155,405,811 for `loss-fence-turning` and
7,299,947 for `loss-fence-stalled`.

The model abstracts these things, and each bounds what a pass shows:

- The batch's end. `Detach` ends the entries its batch names where the
  witness's bound entries are the record's, and refuses the end where a
  binder's entry landed behind the witness. The model holds no version of
  the displaced record for a loop: a peer's end, a flip's mark and the other
  loop's batch write that record and leave this loop's end to commit, where
  the code refuses it and sends nothing, and `Reread` asks the receipt and
  the shard record alone, where `Reconciler::barred_stands` asks the
  displaced record as well. In each of these the model sends where the code
  does not, and its run in which the request takes no effect stands for the
  code's. The four cases that check `Safety` run with the batch's end and
  with no peer's end (`Ends = 0`).
- A listing shows exactly the attached instances: a failed or unreadable
  listing, which drops the first listing (`ZoneLoop::none_listed`,
  `ZoneLoop::forget_sighted` and the fence step's `Unlisted` path), has no
  step, and a detach whose effect is pending stays listed. A survey whose
  zone listing fails reads no row of the volume, and a wait behind it writes
  no barrier unless a fresh sighting of the tick shows a bound instance; a
  row that lists the volume in use with no attachment record, and an
  identifier that is no instance, count as sightings. A detach's effect
  takes no time bound; the standby's attach takes effect within a settle
  period of its admission.
- The listing-to-barrier window. A survey's listing (`Look`), the fence
  step's fresh listing (`Listed`) and the barrier behind each are steps of
  their own, and `FlipUnreachable` ends the relisting window of a listing at
  the next write of the shard record known to have committed, whichever
  writer commits it: the wait's barrier (`Wait`, `Ahead`), the one a stamped
  return owes (`Bar`), the fence's (`Detach`), the post-pass's (`Post`)
  where the step returned with no barrier, the write behind a refusal
  (`Rewrite`), or any other writer's. A receipt write-back that a hold
  refuses follows the committed shard write-back, so the window has ended
  there. A commit that lands between a listing and its barrier commits with
  the relisted instance attached; `LfNoLandBehindListing` reaches it in 24
  states. Where the barrier's shard write-back commits, the window lasts
  from the listing to the barrier of the same step, or to the post-pass of
  the same tick, inside one survey of one loop. A commit that lands in the
  window leaves what the relisting limit below states: the relisted owner on
  the displaced volume, its entry ended by the retirement behind the flip,
  until the retirement's detach takes effect. Under DETACH-RELEASE the
  relisted owner's process released the device before a listing omitted it,
  so each device read of its tenure precedes the flip and the spare's first
  acknowledged INVALIDATE: a GET that it answers behind the flip reads no
  device and hands out no byte. Where that premise fails, and behind a forced
  detach, which it does not cover, the relisted owner can serve older bytes,
  for as long as the relisting limit below says.
- The return-to-post-pass window. A return of the step behind the named
  spare that writes no barrier (`Bare`) leaves the barrier to the tick's
  post-pass (`ZoneLoop::unplanned_barriers`); `LfNoLandBehindReturn` reaches
  a commit that lands between the survey's listing and that post-pass in
  25 states. The window lasts from the survey's listing to the
  post-pass of the same tick, where its shard write-back commits. A commit
  that lands in the window leaves what a commit in the listing-to-barrier
  window leaves, which the relisting limit below states.
- A refused barrier. The store refuses a barrier's shard write-back at a
  version that moved since the witness, and a hold refuses the witness that a
  wait or the post-pass would read for its barrier. The refusal alone ends no
  window. The fence step reads its witness ahead of its fresh listing, so a
  flip that read the newer version ahead of that listing can stand parked;
  and a flip parked ahead of a hold can land ahead of the hold's own shard
  write-back. So the step calls `Reconciler::hold_barrier`, which reads the
  shard record alone, behind the listing, and writes it back at that read. The
  model takes the read and the write as two steps, with the other loop's steps
  between them (`Rebar` or `Withheld`, then `Rewrite`), and ends the window
  only where the write is known to have committed. No step takes that write's
  success for a detach, a flip or a clean listing: the step ends there, and
  the fence's stored witness reads stale at the next survey.
- A write not known to have committed. A barrier whose shard write-back
  fails or stays unknown, and a write behind a refusal that is itself
  refused, fails or stays unknown, end no window (`Missed`): only a write
  known to have committed is counted, and the window stays open to the next
  one, a later survey's or a hold's, and a commit that lands ahead of it
  commits with the relisted instance attached. The code's post-pass tries
  again in the same tick, since `ZoneLoop::covered` counts committed
  barriers alone; the model holds that second try as the attempt's success.
  No bound of one tick holds for a barrier that keeps failing: past the
  fence's bound the loop raises `Alarm(Fence)`. A write-back that the store
  leaves unknown and applies later has no step: it turns the same reads
  stale as a hold's write-back does. A receipt write-back that fails at the
  store over an unheld receipt that stands at the witness's read has no step
  either; the code then sends no request, with its shard write-back
  committed.
- The hold's window. A hold latches at its shard write-back, the second of
  its two writes. `flip_over` sends the shard commit behind its last receipt
  read, at the witness's shard read, so a flip past that read can commit
  between the hold's receipt write and its shard write-back:
  `LfNoLandInsideHold` reaches it in 23 states. From its shard write-back
  on the hold refuses every flip parked at an earlier shard read, and
  `flip_to` reads the receipt held and sends no later one. The window lasts
  from the receipt write to the shard write-back; where the hold's writer
  stops between the two, or its write-back fails, it lasts to the hold's
  barrier behind the next survey that reads the receipt held (`Post`,
  `ZoneLoop::held_barriers`) or to another committed shard write. A flip that
  commits in the window leaves the shard record at the spare and the receipt
  held.
- No hold is released. `Reconciler::release_hold`, the operator's release, has
  no step, so a pass shows nothing of a flip behind a released hold. Behind a
  hold the model drops the settle clock, each fence's origin and first
  listing: only a flip's decision reads it, and no flip is sent over a held
  receipt. A survey that reads the receipt held drops its loop's fence, which
  no later survey reads, and takes the hold's barrier only where a commit is
  parked for it to refuse; the loss evidence turns, and a spare's host reads
  lost, only ahead of the hold.
- The barrier-to-request window. A read of the receipt and the detach request
  behind it are two steps, and no reread orders a provider call against a
  later hold. `DetachUnheld` reads the receipt at the barrier's receipt
  write-back, the authorization of the batch's first request, and at the
  reread ahead of each later one (`Reread`). A receipt written held between
  the write-back and the first request does not stop that request;
  `LfNoHeldRequest` reaches it in 8 states. A receipt written held
  between a later request's reread and that request does not stop it;
  `LfNoHeldLaterRequest` reaches it in 15 states. The code rereads both
  records at the barrier's end (`Reconciler::bar_marked`) and ahead of the
  first request as well (`Reconciler::barred_stands`), which shortens that
  window to the one between a reread and its request; the model leaves both
  rereads out, a superset of the code's runs. One detach request goes out
  behind such a hold, since the next reread refuses, and the code keeps every
  owner, generation and open as a detach sent just ahead of the hold keeps
  them:
  - The hold's own effect. `Reconciler::latch`
    (`crates/kestrike/src/failover/reconcile.rs`) writes the receipt held by an
    exact-version write and then writes the shard record back behind it
    (HOLD-BARRIER, `Reconciler::bar_hold`). `flip_to` then refuses the
    witness's receipt read at the moved version (the compare of the receipt's
    version in `Reconciler::fenced_flip`) and the held receipt behind the
    displaced write (`unheld`, called in `flip_over`), a commit parked at an
    earlier shard read fails its condition, and each later survey of the shard
    waits `Held` (the return of `ZoneLoop::replace` over a held receipt,
    `crates/kestrike/src/failover/zone_loop/replace.rs`). The barrier ahead of
    the request already made every commit parked ahead of it refuse, and none
    is sent over a held receipt. So either no generation moves and the
    displaced owner stays the shard's one owner, or a commit between the hold's
    two writes has moved it to the spare's volume, which the request does not
    name. In both no successor holds state the request could remove.
  - The receipt's next reread. Ahead of each request of the batch the
    step rereads the shard record and the receipt at the barrier's versions
    (`Reconciler::barred_stands`, called in the request loop of
    `ZoneLoop::promote`). The hold moved the receipt, so the reread refuses
    `Conflict` and the batch stops behind the one request the hold came too
    late for; a hold released again leaves the receipt at a later version, and
    the reread refuses it as well. Each of two loops can have one such request
    out.
  - The request itself. It is one graceful detach call (`Attacher::detach`,
    `crates/kestrike/src/failover/zone_loop/sources.rs`, sent in the request
    loop of `ZoneLoop::promote`; a `DetachVolume` with no force, the
    `Attacher::detach` of `crates/kestrike-aws/src/ec2/actions.rs`), and
    `ZoneLoop::fence_sent`
    (`crates/kestrike/src/failover/zone_loop/reclaim.rs`) writes the loop's
    memory alone. Where no commit landed between the hold's two writes, the
    shard record still names the displaced volume active under its owner; the
    receipt stays held and the displaced record keeps the owner's entry as it
    stood; on the device the request detaches the displaced volume from the
    owner's instance with the volume's bytes as they were. It writes nothing a
    later open of the device reads, and it supersedes no device.
- A request late behind its barrier. The barrier is a write of the store and
  the detach request a call of the provider, and no write of the store orders a
  later call of the provider. The code starts each request less than a tick
  behind its barrier's start, which can fall in the next tick, and every case
  lets that one tick pass (`Tick`, by `late`). The first listing then stands a
  settle period behind the request and not a tick more, which
  `first-listing-a-tick-later` shows. A pause without that bound breaks
  `FlipBehindDetaches`, in 22 states under the stalled settings: one loop
  writes its barrier and pauses, the other reads that barrier's version,
  settles and flips, and the paused request goes out inside that settle or
  behind the flip's commit. The code bounds the pause and what follows it:
  - The settle covers a request sent within a tick of its barrier. The other
    loop's origin stands a tick behind its first survey past its read of the
    barrier's version (`ZoneLoop::fence`, `Fencing::stamp`), so its first
    listing stands a tick and a settle period or more behind the barrier, and
    its flip a further settle period behind the survey that follows that
    listing: 310 and 620 seconds at the defaults
    (`TICK_US`, `DETACH_SETTLE_US`).
  - The pause stays below a tick up to the loop's last read of its clock.
    `ZoneLoop::promote` reads the loop's clock (`Budget::in_tick`) ahead of the
    barrier and ahead of each request, and sends none from a tick past its
    survey's time on. A thread
    that stands still between that last read and the send is held by no check,
    and the request's one deadline starts just before its send
    (`fn send` in `crates/kestrike-aws/src/ec2/actions.rs`).
  - `Reconciler::barred_stands` rereads the receipt, the shard record and the
    displaced volume's record ahead of each request, and stops the batch where
    one of the three stands past the version the barrier wrote. A loop
    can settle over clean listings with no write of any of the three, so the
    reread passes until that loop's flip commits. At most one request of the
    paused batch goes out behind the commit, the one whose reread stood ahead
    of it.
  - The request names the displaced volume and an instance the witness binds,
    so behind the flip it reaches no volume the shard record names. A takeover
    on the displaced volume behind the last reread is the third limit of
    `docs/durability-guarantees.md`.
- The relisting limit. A relisting stays open to a flip commit from the
  provider's relisting to the barrier behind a loop's next listing of it: a
  commit applied between the relisting and any loop's next listing
  (`LfNoLandOverRelisting`), between that listing and its barrier
  (`LfNoLandBehindListing`), between a return that writes no barrier and the
  tick's post-pass (`LfNoLandBehindReturn`), or behind a barrier attempt
  that commits nothing commits with the relisted instance attached, and
  `FlipUnreachable` admits that instance on the displaced volume behind the
  flip. No bound of one tick holds for the window. What the commit leaves
  stands outside the model, and the code holds it as follows:
  - The volume. The flip's mark ends the entries of the hosts outside the
    owner and the hosts it keeps, and keeps the owner's live entry
    (FLIP-MARK, `marked`, `crates/kestrike/src/failover/reconcile.rs`).
    The retirement behind the flip (RETIRE-DISPLACED,
    `Reconciler::retire`) writes the volume retired and ends that
    entry with its instance (RETIRE-ENDS, `ended_live`), and
    LEFTOVER-DETACH sends the graceful detach of each instance a survey
    lists on the retired volume (`ZoneLoop::leftovers`,
    `crates/kestrike/src/failover/zone_loop/reclaim.rs`). The
    relisted owner stays attached to the displaced volume, its entry ended
    from the retirement's write on, until that detach takes effect: the next
    clean listing and the reconciliation retire it.
  - What its host cannot do (ENDED-GRANTS-NOTHING). On the displaced
    volume, its owner poll that reads the volume record withdraws on its own
    ended entry (`own_ended`, `crates/kestrike/src/failover/poll.rs`, which
    `recorded` calls and `judge` returns as `Verdict::Withdraw`) and is
    `Deposed` where that record reads retired and the poll read no shard
    record (`judge`); its restart refuses `Local::Ended` (`judge` and `admit`
    of `crates/kestrike/src/failover/restart.rs`), a takeover refuses it
    (`judge` of `crates/kestrike/src/failover/takeover.rs`), its planned
    transfer refuses `Stale(Target)` (`Job::Transfer`,
    `crates/kestrike/src/host/lane.rs`), and the judges admit its
    listed instance and grant it no authority
    (`peers`, `crates/kestrike/src/host/inputs.rs`). On the shard, the flip's
    record names the spare active at the next generation under the spare's
    host (`flipped`, `crates/kestrike/src/failover/flip.rs`), so its
    poll that reads the shard record is `Deposed` and stops every I/O to the
    volume at once (`names`, called in `judge` of poll.rs), and
    its flip request is refused once the record left its `(g, owner, E)`
    (`Retirement::admit`, `crates/kestrike/src/failover/retire.rs`).
  - What its host can do. Its attachment stands until the detach takes
    effect, so until a poll of it reads the shard record or the volume
    record, its serving machine admits I/O within its serving window
    (WINDOW-IS-AVAILABILITY, `crates/kestrike/src/failover/serving.rs`),
    on the displaced volume, which the shard record names in no
    role. That window ends at most one Report window, delta, behind its
    last Report ahead of the flip (`Machine::renew`, serving.rs),
    a bound of the window and none of bytes: the zone loop's loss flip
    serves shared-reach shards alone, since it provisions through
    `loss::decide` (`crates/kestrike/src/failover/loss.rs`), which
    retains a single-reach record, their tenures renew their windows by
    Reports, and the provider premise DETACH-RELEASE of
    `docs/storage-assumptions.md` places that last Report ahead of the
    flip, since the fence's settled listings omit the owner's instance
    only once its process has released the volume's device.
  - The exposure of an acknowledged invalidation (I1). No rule orders the
    spare's first acknowledged INVALIDATE behind the end of that window. The
    spare's fresh start (the opening text of
    `crates/kestrike/src/failover/fresh.rs`) runs on the flip's record and its
    own volume: the bump, the reservation's Register, Acquire and Report there,
    the activation record, Confirm and the fence of every coverage page. Its
    first acknowledged INVALIDATE is a coverage-page compare-and-swap behind
    that fence (ACK-ON-COMMIT,
    `crates/kestrike/src/storage/cache/coverage.rs`). No step of the start
    reads or waits on the displaced owner's window, and the spare's volume
    holds no reservation of the owner's. A GET hit reads no coverage page, so
    the newer fence withdraws the owner only at a coverage-page result of its
    own (`Cause::NewerFence`, serving.rs), and the withhold that refuses hits
    carries no safety (AVAILABILITY-ONLY,
    `crates/kestrike/src/failover/withhold.rs`). DETACH-RELEASE is a premise
    about the provider that no run has proven. Under it the relisted owner's
    process released the device before a listing omitted it, so each device
    read of its tenure precedes the flip and the spare's first acknowledged
    INVALIDATE: a GET that it answers behind the flip reads no device and hands
    out no byte. Where that premise fails, and behind a forced detach, which it
    does not cover, the relisted owner can serve older bytes behind the spare's
    first acknowledged INVALIDATE: for at most one Report window behind the
    flip while each of its store reads succeeds within its deadline and its
    lane and owner threads run, since its first view due
    behind the flip reads the shard record inside that window
    (POLL-WITHIN-WINDOW, `crates/kestrike/src/host/duties.rs`, which
    `Periods::within` holds each period to) and deposes it, and otherwise until
    the leftover detach takes effect, plus delta. No case measures that
    failure, the forced half of DETACH-RELEASE.
- A wait reads no witness: its barrier writes over the fence's stored
  witness, which `Witness`, a committed barrier and the restage alone
  refresh, over a witness read again where a shard record or receipt write
  since the stored witness refuses it, or over a witness read for the
  barrier alone where the loop holds no fence. A stored witness that binds
  no listed instance writes no barrier.
- A barrier with no request. The fence step's barrier stands over the
  survey's rows and its fresh listing together, and the code asks a detach
  for the due instances of the fresh listing alone, so a row that the fresh
  listing omits takes the barrier and no request. The model sends a request
  for each listed instance (`Send`), and its loop then keeps that request in
  memory, owes the barrier behind its return and raises its origin at the next
  survey. A pass shows nothing of a flip behind a barrier with no request.
- `FlipBehindDetaches` reads every detach any loop sent. A fence made fresh
  after a peer's request returned reads that request through its floor alone,
  the making survey's time plus a tick; the reclaim detaches and the attach
  requests of a peer have no step, and the same floor covers them. The loop's
  start floor (`started_us` plus a tick) is outside the model; the fresh
  fence's floor stands for it after a restart.
- Every loop surveys once in every tick, but for a fence step that a case lets
  outlast its tick (`Stalls`) and for detach requests that start in the tick
  behind their barrier's: the loop then takes no survey in the tick its step
  ends in. A restart takes place between two surveys at which the loop owes no
  stamp and no barrier. A loop that stops
  between its two write-backs leaves its return unread; the origin is the
  other loops' reading of the first plus a tick, the limit
  `docs/durability-guarantees.md` states. The barrier behind a stamped return
  is written on the step that reaches the fence (`Bar`) and by a wait's
  barrier that commits its receipt write-back; the model's wait ahead of the
  fence over a clean listing leaves the return unwritten until the loop's next
  step that reaches the fence, as a stopped loop does, where the code writes
  the owed barrier in that wait or in the tick's post-pass
  (`ZoneLoop::sighting_bar`), and in the model the other loops' settle then
  counts from their reading of the first barrier plus a tick. At the model's
  tick that reading covers the stamp of every return that moved the shard
  version, so the barrier behind a return carries no case of its own here;
  the code keeps it on the step that reaches the fence for a return the
  provider answers later than a reader's survey plus a tick.
- The code raises `Fence` at once on each wait ahead of the fence over the
  receipt's fence mark where this loop holds no fence
  (`ZoneLoop::fence_detached`); the model raises it behind the loop's own
  detach and at the bound, a subset of the code's alarms. The
  model's hold is a peer's or an operator's, written by neither loop, and its
  shard write-back can follow its receipt write at any step or not at all.
  The model writes the hold's barrier of the post-pass behind each survey that
  reads the receipt held, where the code writes it until one commits for the
  receipt's request and attempt; no flip is sent over a held receipt, so a
  repeat turns no commit stale that the first left current.
- The alarm ahead of the fence. `AlarmAtBound` holds with steps ahead of the
  fence (`Aheads = 1`). In the code every wait ahead of the fence and every
  return behind the created spare that writes no barrier raises `Fence` once
  the loss stage has stood the fence's bound (FENCE-STAGE,
  `ZoneLoop::stage_past`, `crates/kestrike/src/failover/zone_loop/replace.rs`):
  each through `ZoneLoop::stage_bound`, such as the `Wait(Moved)` of
  PLANNED-HOST in `ZoneLoop::replace`. The stage's start is the loop's own
  memory (`ZoneLoop::keep_stages`): the survey of its create that recorded the
  spare, or else its first survey that read the pending, unheld receipt
  recording the attempt's spare as created, whether or not the loop holds a
  fence, over a clean listing as well. The model gives `Ahead` and `Bare` that
  alarm (`StageAlarm`) and the bound's passage the step `Age`, under weak
  fairness; a restart resets the restarted loop's count and an abandon every
  loop's, as in the code a restarted loop counts from its first survey and the
  next attempt's stage from its own spare, so each postpones the alarm by at
  most one bound. Behind the loop's own detach (`ZoneLoop::fence_detached`,
  `crates/kestrike/src/failover/zone_loop/reclaim.rs`) such a wait or return
  raises `Fence` at once, and a wait ahead of the fence raises it at the
  fence's bound where its loop holds the standing fence and a listing shows an
  attachment or reads none (`ZoneLoop::fence_lingers`, over
  `Fencing::overdue`). A return behind the spare that raises another alarm
  (`Step`, `Foreign`, `Spare`) keeps that alarm, and the model's `Bare` raises
  `Fence` in its place: the model's alarm stands for both. The model's `Wait`
  raises `Fence` at the bound of the fence it restages; the code's
  `Unconfirmed` wait raises it past the loss stage's bound as well.
  `ahead-without-stage-alarm` sets `StageAlarm` to `FALSE` and fails
  `AlarmAtBound` by a lasso whose cycle is `Look`, `Bare` and `Post`, a loop
  that returns behind the named spare at every survey.
- On a tick whose budgets are spent the code's `Replace` step runs only behind
  a standing fence that is overdue or sighted, past the loss stage's bound, or
  where `ZoneLoop::free` admits it, as for a due hold, whose two writes it
  makes, and the tick's post-pass writes the barrier for each shard no step barred
  (`ZoneLoop::unplanned_barriers`); the model's budget is unbounded, and its
  post-pass follows `Bare` and a survey that read the receipt held. The
  post-pass of a shard the tick's plan gives no `Replace` step, as under a zone
  host's hold, is outside the model.
- The binder runs while the spare stands named, where `record_standby` and
  the attach step's `spare_pending` read refuse it (SPARE-CLOSES-ATTACH), so
  its runs are a superset of the code's. The attach is an admission and an
  effect. `BAdmit` is the attach step's read of the shard record, which must
  still name the displaced volume active, and of the spare, which the model
  lets pass. `BLand` is the provider's effect, a flip committed in between or
  not. The request between the two carries no version condition and has no
  step of its own. Two premises bound the attach, and a run that breaks either
  can commit a flip ahead of the attach's effect and violate
  `FlipUnreachable`:
  - An attach is admitted in no tick behind the spare's naming. The code holds
    it: `ZoneLoop::attach` waits `Moved` with no request where
    `Reconciler::spare_pending` reads the named spare under its pending receipt
    (SPARE-CLOSES-ATTACH, `crates/kestrike/src/failover/zone_loop/actuate.rs`),
    which
    `a_spare_the_receipt_records_as_created_holds_an_attach_request_of_the_active_volume`
    checks. The model admits beside a named spare, so it ties the admission to
    the tick of the binder's write-back, which stands for the last shard write
    ahead of the naming.
  - An attach takes effect within one settle period of its admission. This is
    an assumption about the provider, and about the span from the admission's
    read to the request, that no model proves. The code's settle time is
    chosen to cover the landing delay of an earlier request
    (`DETACH_SETTLE_US`, `crates/kestrike/src/failover/zone_loop/config.rs`).

  The clock ends at tick 3, so at these bounds a flip follows only a
  write-back of tick 0, whose attach takes effect by tick 1. The
  binder's controls are runs of that superset, not runs of `record_standby`.
- The origin counts the loop's own detach returns and the moved-version rule;
  the reclaim detaches and attach requests of the witness's bindings that
  `fence_requested` also counts have no step.
- One loop's commit at one read stands for the repeated commits a loop sends
  over that read while the first is in flight: one lands where the other
  would. `Flip` and `Abandon` stand for completed write sequences. A flip
  that stops behind its mark, where `flip_over`'s last receipt read refuses
  `Conflict` or `Held`, leaves the displaced record written and sends no
  shard commit, a run of the model's `Flip` whose commit never lands; an
  abandon that stops behind its retirement writes leaves the shard record
  and the receipt written and the attempt unchanged, a run whose writes turn
  the same reads stale and which the next survey abandons again.
- The clock ends at tick 3, the first tick at which a flip can be sent: a
  fence made at tick 0 takes its first listing at tick 2 and its second at
  tick 3, so the safety cases check the flips of fences made at tick 0
  whose origin no moved shard read raised, the abandon and the binder's
  write-back ahead of them; a flip behind a barrier written at tick 1 or
  later, or behind a raised origin, falls past the clock, and one behind a
  request of tick 1 whose barrier stands at tick 0 falls inside it. A renewal
  with no moved shard read keeps its origin and can still flip at tick 3.
  `loss-fence-late`, to tick 4, reaches a flip behind the flipping loop's own
  detach of tick 1, and none behind a detach of tick 2 or later. It reaches no
  flip whose fence read its witness later than its survey and behind another
  loop's detach: the case checks `LfNoFlipBehindLateWitness`, whose ghost
  `behind` records each such read, and the property holds to tick 4. The
  pending origin puts the earliest such flip at tick 5. So the case shows
  that no such flip stands inside that detach's settle by tick 4, and nothing
  of a flip behind it.
- A pending origin stands in `loss-fence-late` alone. A fence made fresh, or
  made again over a moved version, takes no first listing until its loop's
  next survey raises the origin to that survey's time plus a tick (`Unkept`,
  `Fencing`'s `pending`). So its settle covers a witness read later than its
  survey, behind another loop's detach. A run of `loss-fence-late` to tick 5
  reaches such a flip and keeps `Safety`; no lane holds it, since the loss
  fence's cases already pass the lane's allowance on its runner class. The
  configuration is the one the runner writes for `loss-fence-late`, with
  `MaxTime = 5`: TLC reports `LfNoFlipBehindLateWitness` violated by a trace of
  27 states whose last step is `Land`, and without that property it finds no
  error in 9,085,804 distinct states (the tlaplus `v1.8.0` build of
  2026-12-24). The other cases leave the pending origin out
  (`Pends = 0`): their fences take a first listing a survey ahead of the
  code's, and a flip falls inside tick 3. A step that outlasts its tick
  between the survey and its witness's read is outside every other case. No
  case holds the pending origin beside a binder, an abandon or a wait ahead of
  the fence, so no case runs the two branches of `Sighted` that leave an
  origin pending.
- At a settle period of one tick with one survey a tick, the second clean
  listing stands a settle period behind the first by the tick structure;
  no control removes that spacing alone.
- `DetachUnheld` and `FlipOnLive` restate the guard of the step that sets
  their ghost (the barrier's receipt read, a later request's reread, the
  flip's read of the spare's host); their controls, `barrier-skips-receipt`,
  `later-request-without-reread` and `flip-on-a-lost-host`,
  are reachable counterexamples to the weakened guards. The receipt version
  check of the barrier has no control of its own: the one receipt write of
  the model that leaves the shard record unwritten is a hold's, so
  `barrier-skips-receipt` removes the version check and the held check
  together. A reread checks the versions alone, and a hold moves the
  receipt's.
- The barrier of the code has a third write, which ends the entry of each host
  but the owner that the step detaches, and each reread holds the displaced
  record to the version of that write (`Reconciler::end_named`,
  `Reconciler::barred_stands`). The model leaves both out. An ended entry stays
  bound, so the third write changes nothing the model's listings or witnesses
  compare. Where either check refuses, the code sends no request; the model
  sends it, and a run in which that request takes no effect stands for the
  code's. So the model's runs hold every order of the code's requests and
  more. The order between that write and a takeover's mark is outside the
  model, and `failover/zone_loop_tests/replace_closure.rs` runs it.
- The withdrawal of an attempt over a volume that reads available again, and
  the rejection of its replacement, have no step. The withdrawal makes the
  writes of `Abandon`.
- A same-volume takeover, the reach of the shard record and the volume's
  retirement behind the flip are outside the model; `End` changes no bound
  entry.
- The bound of `FENCE_PERIODS` settle periods is the step `Elapse`, apart from
  the settle clock, and the `Fence` alarm stands for every overdue step that
  neither settles nor flips. The loss stage's bound is the step `Age`, apart
  from the settle clock as well; the model's stage stands from its start,
  where the code's counts from the survey of the spare's create or the
  loop's first survey of the stage.
- The abandon is one step: the spare's retirement, the receipt's next attempt
  and that attempt's create, attach record, attach request and naming on a
  live host, which the code takes over several surveys, and the loss
  evidence the next attempt asks again stands as the tick's. The new spare's
  fence starts at the next survey, so its origin stands earlier than the
  code's, which follows the naming. `abandon-carries-the-fence` keeps the
  abandoning loop's fence across its own writes, which then read as that
  loop's own, and violates `FlipBehindDetaches`: the writes hide a peer's
  barrier ahead of its detach.

Each action of `Next` maps to the code that performs it, or to a declared
abstraction, in one row of [the model links
registry](../verification/models/links.json), under `bash scripts/tool.sh
model-links check`, which [the Lifecycle
section](#put-fill-and-read-lifecycle) describes with the limit of what a
pass shows. Twenty-seven actions are anchored: `Look` to `Fencing::stamp`
and `ZoneLoop::replace`; `Witness` to `Reconciler::witness`,
`Reconciler::displacement`, `ZoneLoop::fence_read`, `ZoneLoop::fence` and
`Fencing::renewed`; `Wait` to `ZoneLoop::unconfirmed`, `fence_restaged`,
`ZoneLoop::barred`, `ZoneLoop::sighting_bar` and `fence_overdue`; `Ahead` to
`ZoneLoop::ahead_of_fence`, `ZoneLoop::barred`, `ZoneLoop::sighting` and
`ZoneLoop::stage_past`; `Bare` to `ZoneLoop::replace` and
`ZoneLoop::stage_bound`; `Post` to `ZoneLoop::unplanned_barriers` and
`ZoneLoop::held_barriers`; `Bar` to `fence_bar_due`, `ZoneLoop::bar`,
`Reconciler::bar`, `Reconciler::bar_marked` and
`Reconciler::versions_stand`; `Listed` to
`ZoneLoop::fence`; `Detach` to `ZoneLoop::promote`, `ZoneLoop::bar` and
`Reconciler::bar_marked`; `Rebar` to `ZoneLoop::bar` and
`Reconciler::hold_barrier`; `Rewrite` to `Reconciler::hold_barrier`,
`Reconciler::write_back`, `Reconciler::bar_hold`, `ZoneLoop::bar` and
`ZoneLoop::sighting_bar`; `Send` to `ZoneLoop::promote`
and `fence_sent`; `Reread` to `ZoneLoop::promote`,
`Reconciler::barred_stands` and `Reconciler::versions_stand`; `Foreign` and
`Keep` to `ZoneLoop::fence`, `Keep` also to `fence_requested`; `Flip` to
`ZoneLoop::promote`,
`Reconciler::flip_to`, `Reconciler::fenced_flip` and the displaced write of
`flip_over`; `Land` to `Client::flip`; `Elapse` to `Fencing::overdue`; `Age`
to `ZoneLoop::keep_stages` and `ZoneLoop::stage_past`; `BRead`, `BWrite` and
`BBack` to `Reconciler::record_standby`; `BAdmit` to `ZoneLoop::attach` and
`Reconciler::spare_pending`; `End` to `Reconciler::end`; `Hold` to
`Reconciler::latch`; `HoldBack` to `Reconciler::bar_hold` and
`Reconciler::write_back`; and `Abandon`
to `spare_host_lost`, `ZoneLoop::abandon` and `Reconciler::abandon`. The
other seven are abstractions, each with its reason in its row. The
[unreached span report](#unreached-spans) leaves this model out.

`loss-fence` is the positive case and covers every action but `Wait`,
`Elapse`, `Age`, `End` and `Evidence`, which its configuration disables;
`loss-fence-turning` checks `Safety` with the evidence turning and covers
`Wait` and `Evidence` beside the actions `loss-fence` covers;
`loss-fence-stalled` checks `Safety` where a fence step can outlast its
tick, the one case that shows what a refused barrier's second write is for;
`loss-fence-late` checks `Safety` where a step can outlast its tick ahead of
its witness's read as well, and covers no action of the binder, the abandon
or a wait ahead of the fence, and neither `Reread` nor `Foreign`, which need
the binder's instance; `loss-fence-live` checks `AlarmAtBound` under
`FairSpec` with `-lncheck final` and no symmetry, checks `TypeOK` alone and
is held to the actions `LOSS_FENCE_LIVE_ACTIONS` names, every action but
`Foreign`, `Reread` and the binder's five. The witnesses in
[LossFenceMC.tla](LossFenceMC.tla) reach a flip that commits (last step
`Land`), a binder that committed ahead of the witness and a flip behind it
(`Land`) and, as violated action properties, a commit that lands while the
relisted owner's instance is attached (`Land`), a commit in flight that a
later shard write made stale (`Land`), a barrier whose receipt write-back a
hold refuses behind the committed shard write-back that ends its listing's
window (`Detach`), the five windows of the split steps (a commit that lands
behind a listing whose barrier has yet to run, `LfNoLandBehindListing`,
`Land`; one behind a return whose post-pass has yet to run,
`LfNoLandBehindReturn`, `Land`; a batch's first detach request over a receipt
written held behind its barrier, `LfNoHeldRequest`, `Send`; a later request
over a receipt written held behind its reread, `LfNoHeldLaterRequest`,
`Send`; a commit between a hold's two writes, `LfNoLandInsideHold`, `Land`),
a `Wait` behind a restart that raises `Fence` (`LfNoRestartedAlarm`, `Wait`,
under the liveness pair's settings), and a flip that commits on the attempt
after an abandon (`LfNoNextFlip`, `Land`). Each mutation removes one rule
and must violate its invariant, but `first-listing-a-tick-later`, which
asks more of the invariant than the code gives; a mutation case checks
`TypeOK` and its named invariant alone:

| Case | Rule removed | Violates | Last step |
|---|---|---|---|
| `binder-without-write-back` | `BBack` commits with no shard write-back, and the attach request follows | `FlipUnreachable` | `BLand` or `Land` |
| `binder-commits-beside-flip` | the same mutation of `BBack` | `BinderOrFlip` | `Land` |
| `detach-without-barrier` | `Detach` writes no barrier behind the fence's listing and lets the request out | `FlipUnreachable` | `Land` |
| `origin-ignores-moved-version` | a moved shard read leaves the origin where it stood | `FlipBehindDetaches` | `Land` |
| `bar-hides-the-moved-version` | a moved shard read behind the loop's own stamped return leaves the origin where it stood, the owed barrier's write-backs hiding the move | `FlipBehindDetaches` | `Land` |
| `first-listing-a-tick-later` | none: the invariant asks a tick more than a settle period between a request's start and the first listing, which a request in the tick behind its barrier's does not leave | `FlipBehindDetaches` | `Land` |
| `fresh-fence-without-floor` | a fence made fresh takes no floor behind its making survey | `FlipBehindDetaches` | `Land` |
| `fresh-fence-not-pending` | where a step can outlast its tick ahead of its witness's read, a fence made fresh takes its first listing with nothing pending | `FlipBehindDetaches` | `Land` |
| `barrier-skips-receipt` | the barrier authorizes the request over a held or moved receipt | `DetachUnheld` | `Detach` |
| `later-request-without-reread` | a later request of a batch goes out with no reread of the receipt and the shard record ahead of it | `DetachUnheld` | `Reread` |
| `batch-without-its-end` | where a fence step can outlast its tick, a batch's first request goes out with no write of the displaced record ahead of it, as the loop sent it before each batch ended its entries | `BatchEndsEntries` (action property) | `Detach` |
| `return-without-post-pass` | the tick's post-pass writes no barrier behind a return of the step that wrote none | `FlipUnreachable` | `Land` |
| `refusal-without-second-write` | where a fence step can outlast its tick, a barrier refused at a moved version ends its step with no second write | `FlipUnreachable` | `Land` |
| `hold-refusal-without-write` | a wait or the post-pass whose witness a hold refuses ends its step with no write of the shard record | `FlipUnreachable` | `Land` |
| `ahead-bars-only-a-held-fence` | a wait ahead of the fence writes the barrier over a fence the loop holds alone | `FlipUnreachable` | `Land` |
| `abandon-carries-the-fence` | the abandon keeps its own loop's fence, whose reads its writes keep current | `FlipBehindDetaches` | `Land` |
| `abandon-without-its-writes` | the abandon writes neither the shard record nor the receipt | `FlipOfAttempt` | `Land` |
| `flip-on-a-lost-host` | the flip goes out while its loop reads the spare's host lost | `FlipOnLive` | `Land` |
| `origin-at-the-moved-survey` | under the turning evidence, a moved shard read raises the origin to that survey alone | `FlipBehindDetaches` | `Land` |
| `wait-without-barrier` | under the turning evidence, the unconfirmed wait writes no barrier over a bound instance its survey listed | `FlipUnreachable` | `Land` |
| `wait-without-restage` | the unconfirmed wait restages no fence | `AlarmAtBound` (temporal) | none: a lasso |
| `ahead-without-stage-alarm` | a wait ahead of the fence and a return behind the named spare raise no `Fence` past the loss stage's bound (`StageAlarm` reads `FALSE`) | `AlarmAtBound` (temporal) | none: a lasso |

A step that owes a barrier and attempts none is told apart from an attempt
that commits nothing: the attempt leaves the listing out of `seen`, and a
step that ends with no attempt adds it, as the end of a step that owes none
does. So each control that removes a barrier write, or the write behind a
refusal, ends the listing's window with nothing written, and a commit that
lands behind it violates `FlipUnreachable`. `DetachUnheld` reads the receipt
at the barrier's receipt write-back and at each later request's reread, so
`barrier-skips-receipt` violates it at `Detach` and
`later-request-without-reread` at `Reread`, the receipt written held behind the
batch's first request. `refusal-without-second-write` passes where every
step ends within its tick: no other loop can settle and park a flip between
a step's witness and its barrier there, so the control runs under the
stalled settings. With the owed barrier's write-backs ahead of the moved
read, as the code had them before `ZoneLoop::fence_read` moved ahead of the
owed barrier, a loop whose return owes the barrier takes a first listing in
the tick of a peer's detach request and flips a settle period short.

The binder's dropped write-back lets the binder read the shard after the
flip's mark and before its commit lands, and both commit; the standby's
attach then lands behind the flip, which is the shorter trace to
`FlipUnreachable`'s violation through `BLand`. Without the barrier ahead of
the detach, a parked commit lands after a loop listed the relisted owner.
With the origin unmoved, a loop that held its fence keeps a first listing
in the tick of a peer's detach request, which started in the tick behind its
barrier's, and without the floor a fence made fresh in the tick of a peer's
barrier and request keeps one there too. With the wait ahead of the fence
barring over a fence it holds alone, a loop that holds none waits there,
lists the relisted owner and writes nothing, and a commit a peer parked lands;
with no barrier in the post-pass a loop that returns behind the named spare
leaves the same commit to land. Under the turning evidence a loop that detached
the relisted owner waits ahead of its fence behind its detach's return and
writes no barrier there; with the origin at the moved survey alone the other
loop then takes its first listing in the tick of that request and flips a
settle period short, and with no barrier in the unconfirmed wait a parked
commit lands after the wait listed the relisted owner. With no restage, a loop
restarted while the loss evidence keeps turning holds no fence and raises no
`Fence`. With no alarm at the loss stage's bound, a loop returns behind the
named spare at every survey, its fence's own bound past and its commit parked,
and raises no `Fence`. Where the abandon keeps its own loop's fence, its writes
read as that loop's own, so a peer's barrier and detach between that loop's
witness and its abandon leave its first listing in place, in the tick of that
request, and its flip on the next attempt lands a settle period short. Where
the abandon writes neither record, a commit the earlier attempt parked lands
on the next attempt; and a flip that goes out while its loop reads the spare's
host lost lands on that spare.

The thirty-nine cases run in the `pr` tier. One run of them at the lane's 8
workers a case on a 32-vCPU aarch64 host, coverage on, took 8,946
case-seconds, with two or three other searches of that host beside each
case: `loss-fence` 2,086 (76,823,846 classes of states), `loss-fence-turning`
4,496 (155,405,811), `LfNoBoundFlip` 321 and each other case under 200. A
run of the tier with nothing beside it on such a host took about 7,760
seconds over all of them but `first-listing-a-tick-later` and
`batch-without-its-end`, on graphs one and a half percent smaller than these:
`loss-fence` about 1,910 (75,671,503 classes of states), `loss-fence-turning`
about 4,040 (153,041,813), and each other case under 230.

## Texts that Quint makes

`suffixClosed/suffixClosed.tla` and `suffixAttempt/suffixCase.tla` are no models of
this suite. Quint 0.33.0 wrote them from `quint/suffix.qnt` and `quint/attempt.qnt`,
which are the models, and `quint-check compiled` holds each to its Quint module byte
for byte, as [the Quint guide](../quint/README.md#tla-texts-of-the-two-modules)
states. `tla-check` and `judge-tlc` take the models directly under `tla/` alone, so
neither runs them.

They stand here for a checker that takes TLA+ and no Quint. Each directory is whole
for TLC: the text, the two modules that it extends beside TLC's own, and two
configurations that differ in their one invariant. The command compares the text
and the two modules, and neither the configurations nor what else stands there.

| Text | `BOUND` | Property | `Witness.cfg` |
|---|---|---|---|
| `suffixClosed.tla` | 12 | `ClosedReleaseUnclaimed` | `neverClosedReleaseRecovered` |
| `suffixCase.tla` | 18 | `suffixCase_attempt_StaleAttemptServesNoHit` | `suffixCase_attempt_neverRecoveredOldBytesRefused` |

A search under the first configuration ends with no violation. One under
`Witness.cfg` ends at a violation, which shows a run that reaches the state that
the property is about. A schedule ends at `BOUND`, so both leave deadlocks unchecked.

`Apalache.tla` and `Variants.tla` are Apalache 0.62.1's own files, under the Apache
License 2.0, whose text in Apalache's archive is [APALACHE-LICENSE](APALACHE-LICENSE).
One line of `Variants.tla` was changed: it names a code review in square brackets
where Apalache's file links it, and says there that it was changed.
