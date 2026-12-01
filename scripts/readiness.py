#!/usr/bin/env python3
"""Check the failover readiness record: the gates that keep failover closed, the pinned files it reads, each
failure scenario's evidence by kind, the graded items and their floors, the wave plan and authority roles, and the
runbook index against the alarm catalog; judge supplied evidence against it into a readiness recommendation; and
write the record's pins from the files they name.

Usage:
  readiness.py check [--record F]
  readiness.py judge --inputs F [--record F] [--output F]
  readiness.py pin [--record F]
  readiness.py digest RUNBOOK

The record is `verification/readiness/failover.json`, read by this script and its tests. It holds:
  record    "failover-readiness", and `version`, an integer from 1 to 2^64 - 1.
  parent    `digest`, the acceptance record's description of a body digest, and the specification #120 and the plan
            #255, each {issue, body_sha256}. #120's entry equals the acceptance record's contract pin; #255's digest
            is checked for its SHA-256 shape only. Compute it as the SHA-256 of the issue's `body` field decoded from
            the GitHub REST API's JSON response, keeping any newline the body holds and adding none.
  pins      one key per file of PINS, each the SHA-256 of that file's bytes; a key may read null but is never absent.
            The acceptance record and the two profile manifests are always pinned. The game-day catalog, the runbook
            index and the alarm catalog may read null; a null pin skips the byte comparison and adds an open item to
            the gate PINS names for it, beside the reasons the rules that judge the file list for that gate. A
            present optional file holds at most INPUT_LIMIT bytes. A change to a file whose pin is not null updates
            that pin here in the same change, which `pin` writes.
  kinds     the evidence kinds KINDS, in order: the acceptance record's evidence kinds `model`, `simulation`,
            `hardware` and `store`, then `staging`, `rehearsal` and `review`.
  gates     the GATES in order, each {owner, lifts_when, lifted}. A lift is a reviewed diff of this record. A lift of a
            DEFERRED gate also needs a change to this check that replaces its standing reason with a rule judging the
            evidence. `budgets`, `authority`, `evidence-age` and the gates of the optional pins (`gamedays`,
            `runbooks` and `monitors`) lift once the rules below list no reason, and `judge` grades a lift of an
            optional pin's gate, and of `real-path`, against its items (LIFT_EVIDENCE).
  sources   the readiness record's own evidence sources, each {kind, owner, evidence}. A citation `source:item` names
            a source of this table and one receipt that source holds, or, as `gameday:<GD-n>`, a package of the
            game-day catalog; `check` reads the item as an identifier and reads no receipt.
  classes   one row per failure scenario: `meaning`, `failure_class` (FC1 to FC12 with a null `requirement`, or null
            with the `requirement` the row evidences: `R1` to `R12` of the plan #255, or `#120 R<n>` of the
            specification), `delegated` (null, `acceptance`, or the owners of a case they keep), `evidence` (kind ->
            citations `source:item`) and `excluded` (kind -> {reason, owner}). The `staging` kind is always cited or
            excluded; another kind neither cited nor excluded is open.
  items     one graded criterion each, in one of the DOMAINS: `id`, `domain`, `class` (a class row or null),
            `requirement` (its class row's requirement when that row names one), `criterion`, `kind`, `source`,
            `applicability` (`applicable`, or {not_applicable: reason, approver: null until the owner approves}, only
            off the floors or on the retention floor),
            `invalidators` (labels of INVALIDATORS, each naming the change that voids the item's evidence; the
            check reads the labels and observes no change, and `max_age_days` is the clock for state outside the
            repository), `max_age_days` (null until the owner sets it), `floor` (a FLOORS id or null) and
            `gap_owner`. An applicable item of a class row holds no kind that row excludes. A source is null (an
            open gap), `review` (a named reviewer grades it),
            `gate:<id>` (read from the gate's lift, a reviewed diff this check contradicts while the repository's
            evidence does; only the activation floor item named for one of ACTIVATION's gates cites it, at the kind
            ACTIVATION gives), `acceptance:<class>/<column>` (the acceptance judge's cell of a delegated class at that
            column and the item's kind, a cell the acceptance record cites evidence in; a safety or retention floor item
            reads its own column, and a cold class claims no retention; a safety or retention floor item of a delegated
            class at an acceptance kind cites its own cell or is an open gap),
            `record:<catalog id>` (credited through its lane, of the job's kind in JOB_KINDS), `runbook:<index id>`
            (rehearsal), `gameday:<GD-n>` (of its package's MODE_KINDS kind), `hit-gate` or `fis:<profile>`
            (hardware). A review item cites a reviewer or its gate.
  floors    FLOORS id -> meaning: the floor classes of item no exception may cover; each item names its floor. A
            retention floor item may still read not applicable where its scenario recovers no shard, with a reason
            the owner's approver accepts; it then holds no retained set, and a warm acceptance class's retention
            item reads applicable. The wave-halt and safety-alarms floors hold each item FLOOR_ITEMS names, at its
            kind, and may hold more.
  waves     {unit: az-color, order, authorization: AUTHORIZATION}, the fields a wave's authorization names.
  authority the ROLES, each null or a role the owner names.
  unmapped  failure class id -> the reason no class row names it.

The runbook index `docs/runbooks/failover/index.json` is {index, version, sections, entries}, version the integer 2,
parsed from the bytes its pin covers; an absent file reads as an index with no section and no entry. `sections` lists,
for a section of the runbook README ({anchor, sources}: an anchor of the README once, "" for the whole README), the
production sources that section cites, each {path, symbol} a source anchor as an action's is: every line of the README
that cites a production source lies in a listed section that anchors that file, and a listed source is one its section
cites. An entry is one runbook slug: `id` the slug
(SLUG: a letter or digit, then letters, digits, `-` and `_`), `file` the runbook, a UTF-8 file of at most INPUT_LIMIT
bytes under `docs/runbooks/failover/` named by its own resolved path, `kind` (procedure or investigation), `actions`
({path, symbol, sha256}: a source anchor, its path the source's repository-relative one, resolving as production code in
a source that decodes as its language reads it, and the SHA-256 of that source's bytes when rehearsed, null on a DRAFT
entry), `alarms`, `status` (STATUSES), `verified_sha256`, `verified_revision`, `rungs`, `paths`, `limitations` and
`rehearsal` ({record_sha256, executor, author, date, result of RESULTS} or null). Each alarm catalog `runbook` slug
needs an entry, and an entry no row names holds no alarms, of either kind. `executor` and `author` are opaque handles
copied from the rehearsal record, which stays outside the repository under `record_sha256`; the check compares the
handles and reads no record. VERIFIED needs a MET rehearsal and no limitations, VERIFIED WITH LIMITATIONS a MET one and
its limitations; either needs the tabletop rung, at least one path, a verified digest and revision, and each action's
sha256. The README's rung rule (`live_rungs`) holds an entry to the isolated-live or game-day rung when a paging row
names it, when the guide that row names reaches its file for the alarm (`routed`: a line of the guide that holds the
alarm's id holds the file's name, each whole or split by plain markup; a line that holds the id holds a bracket
outside a plain inline link while the guide names the file anywhere; or the guide is outside plain text, and then
reaches every procedure),
when its file names IRREVERSIBLE or HIGH-BLAST-RADIUS anywhere, in the header's row, a step's Effect field or any
other line, whole or split by plain markup (RISKY), when its header states no mild effect
(`stated_effect`: the README's header table under the title, its rows HEADER_ROWS in order, with a READ-ONLY or
REVERSIBLE cell in plain text), or when it states one over text the check does not read in full (`plainly`: outside
fenced blocks and code spans, a tag other than one closed anchor that leads its line or a link other than
`[text](destination)` with a plain destination; on any line, a comment opener or a run of three backticks or tildes
off the first column; a character outside ASCII). A code span is one the check pairs on one line (`unspanned`): on a
line that keeps a backtick outside those spans or opens one inside a link, a tag, a web address or a footnote's
label, and on each line after it up to a blank line or a fenced block,
every `<` and every link of another form counts as outside one. The check reads text and not the page,
so every form it cannot read in full is held; such an
entry that is neither DRAFT nor STALE and lists neither rung is an open item of the `runbooks` gate, so a tabletop alone
lifts no gate for it. `paths` lists the file's anchors the rehearsal exercised, each a heading slug or an explicit
anchor of the file (`anchors`). A PARTIAL, NOT_MET or INVALID rehearsal stays on a DRAFT entry. `verified_revision` is
checked for its commit shape only. One file may serve several slugs, one entry each, and entries that share a file
carry equal SHARED fields: one list of actions, one verification and one rehearsal. `verified_sha256` is the digest
of what the rehearsal ran (`rested_digest`): the SHA-256 of the runbook's bytes for a runbook that links no README
section, and otherwise the SHA-256 of the 32-byte SHA-256 digests of the runbook's bytes and of each section of
`docs/runbooks/failover/README.md` it links, in the README's order
(`cited_anchors`, `cited_sections`; a link whose destination is `README.md#anchor` cites that section, an explicit
anchor directly above a heading names that heading's section, and a link to the README in any other spelling, like
any other place the runbook holds the name README.md, as written or `decoded`, cites the whole README), so a runbook
that names no README.md is hashed alone. While the README holds a block, a tag or a heading the scan does not read as
the page does (`sectioned`: a comment opener or a fence run anywhere but at a line's first column, an HTML tag
outside a code span other than a closed anchor that leads its line, a `<` on a line whose code spans the check
cannot tell (`unspanned`), a `<` behind the end of a comment block on its
line, a heading with markup, an underlined heading, a heading behind a quote marker, a list marker or four columns),
no link to one of its anchors resolves.
A byte change of the file, of a
README section it links, of a source such a section cites (the entry's digest holds each such file's SHA-256 as its
own rehearsal met it, `rested_digest`) or of an action's source
after its digest was recorded reads STALE, as does a linked README
anchor the README no longer holds; an edit of a README section no rehearsed runbook links stales no entry. The alarm
catalog is {rows: [...]}, each row carrying `id`, `severity` (page or ticket), `runbook` (a SLUG, the id of its
runbook's index entry) and, when stated, `basis` (an object from each number of the row to the label of its basis; any
other value but null is refused). An entry's `alarms` are exactly the rows whose `runbook` is its id. A paging row whose
`runbook` names no index entry is refused, and a ticket row whose `runbook` names none is an open item of the `runbooks`
gate.

The game-day catalog `verification/readiness/gamedays.json` is {catalog, version, run_rule, budgets, entries}.
`run_rule` is the text every run obeys. Its budgets are BUDGETS in order with the units it fixes, each {unit, meaning,
value}, the value null until the owner sets it. The entries are GD-1 to GD-14 in order, each with `id`, `mode` (the one
GAMEDAY_MODES fixes; MODE_KINDS maps it to the kind it produces: a causal or rehearsal package runs in staging and
grades staging items, a tabletop grades rehearsal items), `class` (the class row of its items, or null when its items
name no class), `claim`, `not_claimed`, `hypothesis` ({clause, bound, items}: a bound naming a budget or null, and the
package's items the clause grades, which together cover them; GAMEDAY_BOUNDS fixes which budget bounds which item of
each package), `injection` ({action, profile}: the profile a name of `scripts/fis-profiles.json` whose action
GAMEDAY_ACTIONS fixes for the package, or null for a package it names no action for), `oracle` ({reach, expected}: how
the run shows it reached its intended fault, and the outcome it records), `guardrail` (abort conditions), `restoration`
({class, steps}: `automatic` when the system returns to its prior state without an operator, `persistent-manual` when an
operator step restores it, and `destructive` when state the run changed cannot be restored; a tabletop injects no
profile and restores `automatic`, and a package of HOST_STOPS never restores `automatic`), `prerequisites` (as many
distinct texts as GAMEDAY_PREREQUISITES counts: a missing one carries `TBD - BLOCKS EXECUTION` and a met one stays
listed without it; a prerequisite names the environment or a capability the runbooks mark blocked, and the access a
runbook step states for itself is the runbook's), `runbooks` (index ids), `items` (the items whose source names the
package) and `judge` (the owning judge, named by its key among the receipt's owning judges: the judge whose rules
re-derive the package's result from its run records, which `judge` reruns over a run's evidence, or null when none
does; it equals the key GAMEDAY_JUDGES fixes for the package, and GAMEDAY_JUDGES names a package exactly where
GAMEDAY_CONFIRMS holds the
function that confirms its run record by that rerun). A run record reads VERIFIED only through its package's function
in GAMEDAY_CONFIRMS, so a package with a null `judge` is never VERIFIED: its run record grades at most UNVERIFIED
marked `unjudged`. A clause with a bound
grades only items off the floors, so a missed budget is a gap an exception may cover, and each class with a staging
safety floor item keeps its simulation safety item on the floor beside it. GAMEDAY_SAFETY fixes the items of each
package that stay on the safety floor, so no exception covers a staged safety failure, each item of a package carries
the `guardrail` invalidator and, where the package names a profile, the `manifest` one, and each item of a tabletop
carries the `runbook` invalidator, since the tabletop walks a runbook; so does each item of a rehearsal that lists a
runbook, since its run carries out that runbook's procedure and a changed step changes what the run must show; and so
does each item of a package whose oracle's `expected` names the runbook index (RUNBOOK_INDEX), since a runbook's new
revision voids the link its run observed. A causal package injects a fault and states its expected outcome in its own
entry, which its digest covers; the runbooks it lists supply the reads, waits and approvals its prerequisites name, so
its items owe no `runbook` label by that list. The label declares the change, and the digest below reads neither a
runbook file nor the index. A package's digest is `canonical` of its
entry without its `judge`, the run rule, the budgets its clauses name and, when it names a profile, the profile's row
with the manifest fields the controller reads for it, so a change to one of them stales only the run records of the
packages that read it. A row
cites a package as `gameday:<GD-n>` under its mode's kind, only a package that grades one of the row's items, and every
class a package grades cites it so. Run records stay outside the repository.

The record holds at most RECORD_LIMIT bytes, and `check` refuses a larger file before it reads any of them. Class and
source names are lowercase words joined by hyphens, every text field holds a character other than whitespace, and a
citation holds none. A row delegated to `acceptance` names the failure class DELEGATED_FAILURE_CLASSES binds its
acceptance class to, and cites `acceptance:<class>` under each of the acceptance record's four evidence kinds, its unrun
kinds included; it defers each of those cells to the acceptance record's verdict. Its `staging` cell holds a written
exclusion, and its `rehearsal` and `review` cells hold no citation and read excluded or open. DELEGATED_FAILURE_CLASSES
holds one entry per acceptance class; `check` binds only those rows' failure classes, and every other row's failure
class or requirement is a label the reviewed record sets.

`check` loads `scripts/acceptance.py` and runs its context and its `check` over the committed acceptance record,
manifest, measurement records and catalog (the measurement frame's check runs `cargo` to resolve source anchors, so this
needs the Rust toolchain). It reads the always-pinned files before that context, judges the acceptance record and the
hardware manifest from the bytes it compares with their pins and the Quint manifest from the bytes the acceptance
context hashed, and refuses a repeated object key in the record, the acceptance record, the hardware manifest or the
Quint manifest. The real-path gate's reasons are the open items `scripts/hit-gate.py`'s `check` lists for that manifest,
plus the platform row rule. It refuses, with exit 2, DELEGATED_FAILURE_CLASSES keyed other than the acceptance record's
classes, and a record off these rules: a record over RECORD_LIMIT bytes; keys other than KEYS; a kind other than
"failover-readiness" or a version off its range; parent keys other than PARENT_KEYS or plan keys other than PLAN_KEYS; a
parent other than the acceptance record's digest description, its contract pin and the plan at a SHA-256; pin keys other
than PINS, a pin other than its file's bytes, a pin naming an absent file, or a null pin of an always-pinned file; kinds
other than KINDS; gate ids other than GATES in GATES order, or a gate with other keys than GATE_KEYS, an owner or
lifts_when that is empty or blank, or a non-boolean `lifted`; a lift the repository's evidence contradicts
(`contradictions`); a source or class name off the name rule; a source other than {kind, owner, evidence} of a kind,
named `acceptance` or like an acceptance record source, or cited by no row; a row with other keys than CLASS_KEYS, no
meaning, or neither of the two failure class and requirement pairs; a citation list that is empty or repeats an entry; a
citation that holds whitespace or names no source and item, names a source absent from the table, or names a source
whose kind is not the kind it is cited under, so a rehearsal never fills a staging cell and a staging run never fills a
hardware cell; a citation whose source the acceptance record names or whose item is a catalog record or package id the
acceptance record cites, since one receipt has one home; a citation of `acceptance` by a row not delegated to it; a row
delegated to `acceptance` that is no acceptance class, names another failure class than DELEGATED_FAILURE_CLASSES binds,
or cites anything but `acceptance:<class>` under each acceptance evidence kind; acceptance classes not all delegated; a
row delegated to named owners that cites anything or leaves a kind unexcluded; a nondelegated row that names a failure
class and excludes every kind; a failure class whose every row excludes every kind; a kind both cited and excluded; a
failure class FC1 to FC12 that no row names and no `unmapped` entry explains, or that a row names and `unmapped` also
lists; an item off its shape, with no criterion, of a kind its class row excludes, or whose source breaks the grammar
above or cites a catalog record the acceptance record cites; a domain with no item; floors other than FLOORS, a floor
with no item, an activation floor other than the items of ACTIVATION's gates, a wave-halt or safety-alarms floor without
each item FLOOR_ITEMS names at its kind, a cold class holding a retention floor item, a warm acceptance class whose
retention floor item reads not applicable, or a class row (other than one delegated to named owners or excluding every
kind) without a safety item and, when warm, a retention item, at most one of each per kind; waves or authority off their
shape; a malformed runbook index, alarm catalog or fault-injection profile table, or one that repeats an object key; an
optional pinned file, runbook file or action source over INPUT_LIMIT bytes; an alarm row or index entry whose runbook id
is no SLUG; an index entry whose file is no UTF-8 file under `docs/runbooks/failover/` in its own spelling; an index
entry whose action anchor does not resolve, or whose action source does not decode, which reads STALE and names the
anchor; an action path in another spelling than its source's repository-relative one; a DRAFT entry's action that holds
a digest; rehearsal paths that name no anchor of the file; an entry whose alarms are not the present catalog's rows that
link it; a paging alarm row whose runbook names no index entry; an entry other than DRAFT without the rehearsal, rung,
paths, digests and revision its status needs; a rehearsal whose executor is its author, compared without case or
surrounding space; entries of one file that differ; any class row with neither a staging citation nor a written staging
exclusion; a citation of a package that grades none of the row's items, or of a package id under a source other than
`gameday`; a source named `gameday`; a fault-injection manifest without its profiles and eligible-types maps; a
malformed game-day catalog, budgets or units other than BUDGETS, a mode other than GAMEDAY_MODES fixes, budget bindings
other than GAMEDAY_BOUNDS fixes, a profile whose action is not the one GAMEDAY_ACTIONS fixes or is no eligible action,
prerequisites other than as many distinct texts as GAMEDAY_PREREQUISITES counts, a package that grades no item, whose
clause items do not cover its items, whose items are not the items citing it, whose class is none of its items' classes,
or whose graded class cites it under no cell of its kind; a bounded clause that grades a floor item; a package whose
safety floor items are not the ones GAMEDAY_SAFETY fixes; a tabletop with a profile, a restoration other than
`automatic`, a floor item or an item without the `runbook` invalidator; a rehearsal that lists a runbook, or a package
whose oracle reads the runbook index, with an item without that invalidator; a package item without the `guardrail`
invalidator or, where its package names a profile, the `manifest` one; a package that stops or restarts hosts, a
partition or an AZ (HOST_STOPS) without the guardrails HOST_GUARD or with an `automatic` restoration; and a class row of
its own whose safety floor lacks its simulation item while it leaves simulation unexcluded.

On a well-formed record it prints a JSON report and then the line NOT READY, and exits 0: `gates`, every gate that reads
`lifted: false`, in record order; `open`, each gate whose lift this check contradicts with the contradictions a lift
would meet, and each gate that carries STANDING's note (a gate missing from `open` stays open while it reads
`lifted: false`, and its lift is a reviewed diff this check holds no evidence against); `failure_classes`, each failure
class FC1 to FC12 with the rows that name it;
`unmapped`, the record's reasons; and per row its failure class, its requirement, its delegate, its open kinds, its
excluded kinds and, for a row delegated to `acceptance`, the evidence kinds the acceptance record lists unrun for its
class; the items per domain and per floor, each not-applicable item with its reason and approver, and `gaps`, each
applicable item with a null source and its gap owner (a source names where an item's grade is read, and the check reads
no grade, so an item with a source may still hold no evidence); each index entry's status, STALE when its file's bytes
and the README sections it links differ from `verified_sha256`; and the alarm cross-check, `skipped` while the alarm
catalog is absent. Under `evidence-age` each item with a null `max_age_days` reads POLICY UNDEFINED, under `authority`
each null role, launch and risk naming one role, and each not-applicable item with no approver are open, and under
`runbooks` each DRAFT, STALE or VERIFIED WITH LIMITATIONS entry (with its limitations), each entry the rung rule holds
without a live rung and each ticket row with no entry is open, as is an index with no entry, an absent catalog, a
present catalog with a null pin and a catalog with no row. Under `gamedays` each package's TBD prerequisites, null
budgets and a tabletop's empty `runbooks` block it; under `budgets` each null budget is open, as is a null game-day
catalog pin and an absent catalog; the report lists each package's mode, kind, digest and blockers. Under
`monitors` the rows with the label `assumed` under any number, the rows stating no basis (absent, null or empty) and
a catalog with no row are open. While `monitors`, `runbooks` or `gamedays` is unlifted and its file pinned,
the report adds STANDING's reason under `open`: this check judges the definitions only (for `runbooks` it holds no
inventory of operator actions). That reason is a note that contradicts no lift, and `judge` grades a lift of any of them
against its items (LIFT_EVIDENCE). `unrun` lists whole kinds; `acceptance.py check` prints the gaps within a cited
kind. A pass shows that the record is well formed, agrees with its pins and lifts only gates that the committed
acceptance record, Quint manifest, obligation catalog, hardware manifest, pins, item table, authority roles, runbook
index, alarm catalog and game-day catalog leave uncontradicted. It judges the shape and links of those files and no
receipt: neither that evidence is fresh, that an alarm reaches its route, that a rehearsal happened, that a game day ran
nor that a wave is authorized. Every pass prints NOT READY, because a verdict needs the evidence receipts that only
`judge` reads.

`pin` writes the pins `check` compares. It reads the record and, as `check` reads them, the files PINS names, and
replaces the text of each pin's value that is not null and differs from the SHA-256 of its file's bytes with that
digest (`pin_digests`, which gives `check` the value it compares each pin with). Every other byte of the record stays
as it was, key order and layout included, and a record whose pins already agree is not written. A null pin stays null
whether or not its file exists: pinning an optional file is a reviewed line of the record. `pin` builds no context and
runs no rule of `check` beyond the pins' own, so it needs no Rust toolchain. The two `body_sha256` values under
`parent` are digests of issue bodies, which no file of the tree holds, and `pin` leaves them. It prints one line per
pin it wrote, `wrote pin <key>: <digest> of <path>`, and exits 0; each pin that is not null then equals its file's
digest, which shows nothing about the files' contents or the record's other rules, so `check` still judges both. It
exits 2, with the record as it was and nothing printed on standard output, for a record that is unreadable, over
RECORD_LIMIT bytes, no JSON or one that repeats an object key; for one that holds a byte outside ASCII, since the write
encodes text as the process's locale does; for pin keys other than PINS; for a null pin of an always-pinned file; for
an always-pinned file that is absent or unreadable; for a pin that is not null and names an absent optional file, since
unpinning a removed file is a line the change that removes it writes; for an optional file that is a link, no regular
file or over INPUT_LIMIT bytes; and for a write that fails. The record is replaced, at the path its links and `..`
steps resolve to, by a synced sibling file renamed over it (`write_receipt` of `scripts/hit-gate.py`).

`judge` runs `check`, so it needs the Rust toolchain too, then reads an inputs file (INPUT_KEYS):
  revision    the 40-hex release revision that acceptance, lane, hit-gate, fault-injection and game-day evidence must
              name; `date` the judging day (YYYY-MM-DD), which aging and exception expiry read. The judge reads the
              record, the pinned files, the committed evidence and every script a judge loads from the tree it
              runs in, so it runs in a git checkout of `revision` and refuses, with exit 2, a checkout at another
              commit, one holding a tracked file that differs from that commit in the working tree or the index
              or that an index flag (assume-unchanged, skip-worktree) hides from git's comparison, and one git
              cannot read. The tree state is the one `git status` and `git ls-files -v` report at the time of the
              check; untracked files (the inputs, the evidence, the receipt) are admitted. An explicit `--record`
              is judged as read and named by `record_sha256`.
  acceptance  an inputs file of `scripts/acceptance.py judge`, judged by it read-only; the acceptance record's classes
              carry their lane, package and comparison evidence, so this file is the one input that supplies them,
              recovery package campaigns included. A lane evidence path and a package, comparison or sizing file it
              names are resolved as a `lanes` path is, and one that does not resolve refuses the file.
  lanes       [{job, module, evidence}], each credited by `scripts/verify-receipts.py credit --receipt --read-only`
              through the acceptance judge's lane runner, after a path that does not resolve (a symbolic link
              loop) and a tree that hit-gate.py's plain_tree refuses (a link, a special file, a file over its
              READ_LIMIT bytes, or more entries or depth than its bounds) are refused; a lane receipt naming another
              revision reads STALE.
  hit_gate    a hit-gate campaign, judged by `scripts/hit-gate.py`; its candidate is the revision.
  fis         {profile: {episode, lane}}: a fault-injection episode receipt in the controller's version 1 envelope,
              checked for its profile and episode id, and the hardware lane receipt of that episode, which
              `scripts/hardware-lane.py judge_profile` re-validates at the revision under the pinned manifest; the
              lane receipt must carry the hardware lane's envelope and the pinned profile's lane profile and role.
              `lane` is null only for an episode that failed to inject or reads INVALID before a launch.
  gamedays    [{id, package_sha256, catalog_sha256, record}]: a run record kept outside the repository. The record holds
              `id`, `mode`, `revision`, `run_status`, `verdict`, `package_sha256` and `catalog_sha256` (equal to the
              inputs entry's, the latter the package digest `check` reports), optional per-item `objectives` (item ->
              MET, NOT_MET or INVALID) and `date`, and for a tabletop `executor`, who walked it, and `author`, who wrote
              it, two attested names the judge compares as text. The entry of RERUN (GD-2, the one package the tool
              `gameday-judge` judges) also holds `seal_sha256`, the SHA-256 of the evidence directory's seal
              `injection/collected.json` as the stop controller printed it, and `evidence`, that directory or null,
              which `--output` may not lie inside. The inputs file pins the seal apart from the directory, so a
              directory sealed again after its collection changed no longer matches the pin. For RERUN the judge refuses
              a record whose `seal.sha256` differs from the pin, starts `gameday-judge` through `scripts/tool.sh`
              over `evidence` under the committed catalog and profiles, which it writes with the record into a
              directory of its own under the checkout's `target` and removes (the launcher builds the tool there, for
              this rerun alone, from the checkout's sources), refuses the evidence when the rerun's
              seal differs from the pin, and refuses a record whose keys or values differ from the rerun's record,
              naming the stated and the rerun's `run_status` and `verdict`. Either seal refusal reads MISSING; a record
              that differs from the rerun's reads FAILED when the rerun reads DISPROVEN and MISSING otherwise. A null or
              absent `evidence`, or a directory the game-day judge refuses (its refusal passed on, a wrong-shaped
              directory or a file over its size limit among them), or a rerun whose exit contradicts its record's
              verdict, leaves the record unconfirmed: a grade it would read
              VERIFIED reads UNVERIFIED with that reason. For every other package the record's `verdict` and
              `objectives` are its producer's attestation: the judge checks the record's bindings and reads the outcome
              as stated, and since no script re-derives that outcome, a grade it would read VERIFIED reads UNVERIFIED
              marked `unjudged` (see the catalog's `judge`). One record per package: the receipt covers the runs
              supplied, and the owner reads any earlier attempt apart.
  runbooks    {index id: rehearsal record file}, each id an index entry. The judge hashes the file's bytes and
              compares the SHA-256 with the `record_sha256` the committed entry records, so the operator holds the
              record the reviewed index names. The bytes are hashed and left unparsed: the entry's result, paths,
              executor and author are the record's reviewed summary. A runbook item binds by bytes: the runbook
              file's digest and each action source's digest, which `check` compares on every run, and this
              record's digest. The entry's `verified_revision` names the commit the rehearsal ran against, an
              earlier commit than any that holds the entry, so the judge compares it with no revision.
  reviews     [{item, reviewer, revision, date, artifact_sha256, grade, reason}] for items whose source is `review`,
              with a named reviewer and reason, the 40-hex release revision the reviewer graded and a grade of
              REVIEW_GRADES. `artifact_sha256` is the reviewer's handle for an artifact kept outside the
              repository: the judge checks its SHA-256 shape and copies it into the receipt, where the wave's
              authorizer reads the artifact behind it.
  exceptions  [{item, reason, risk_owner, approver, expiry, compensating_control}].
Every file this script decodes itself is decoded with distinct object keys; the files the acceptance inputs file or a
hit-gate campaign names are decoded by their owning judges. Each item reads one of GRADES. An item that is not
applicable reads NOT APPLICABLE once its approver is set, MISSING before. Otherwise its source decides. A game-day run
record, a fault-injection episode and a lane receipt are checked for their bindings before their verdict, and a GD-2 run
record against its pinned seal and the game-day judge's rerun after its bindings (see `gamedays`); an index
entry's DRAFT or STALE status decides before its supplied record. A null source, an absent input or an absent reviewer
entry reads MISSING; evidence naming no revision, evidence its owning judge refuses or a record of another filled
package reads UNVERIFIED; a run record of another game-day package id or mode is refused and reads MISSING; evidence
bound to another revision, package definition, fault-injection action, test timeout, profile digest or manifest file,
hardware manifest, rehearsal record or runbook bytes reads STALE. Then INVALID or FAILED_TO_INJECT reads MISSING; a
fail, DISPROVEN or
NOT_MET reads FAILED, also from a halted run or a tabletop without an independent executor, as does the preservation
floor item `suffix-damage` while a hit-gate receipt at the revision hands preservation off; INCONCLUSIVE, a run other
than COMPLETED, a tabletop without an executor apart from its author, a demoted acceptance column, a DRAFT runbook or
one VERIFIED WITH LIMITATIONS, which names them, reads UNVERIFIED; and a pass, HELD of a causal run or episode or MET of
a rehearsal or tabletop reads VERIFIED, a verdict outside its mode's words UNVERIFIED. A run record of a package that
GAMEDAY_CONFIRMS names no confirming function for, which is each package whose catalog entry names no owning judge,
that would read VERIFIED after aging reads UNVERIFIED instead, marked `unjudged`, its reason the producer's verdict
followed by `unjudged`; every other grade of it stands. A fault-injection episode also
verifies when the controller's own abort stopped it, and a HELD episode verifies only with its release proof, the
manifest its lane receipt ran under, no custody in doubt, and the SHA-256 of the lane receipt judged here, the
`canonical` digest of the pinned fault-injection profile and the SHA-256 of the pinned fault-injection manifest file,
whose top-level fields admit the controller's targets, which the episode names as `lane_receipt_sha256`,
`profile_sha256` and `fis_profiles_sha256`. Its fault window is read from the lane receipt: each `observed` event a
case records carries, under
`after`, the controller's latest mark when the lane appended it, and the episode verifies only when a `timeout` event's
mark equals `effect_window.start_ordinal` and either a `restored` event's mark equals `effect_window.end_ordinal`, past
that timeout, or the `stop` event at `stop_under_fault` follows that timeout under the start mark. The episode's
`status`, `verdict`, `abort` and doubt flags are the controller's attestation of what the provider reported, which
no file the inputs name records. Hit latency reads FAILED on a pacing handoff or a failed cell outside the publish
phase and UNVERIFIED on a preservation handoff alone; a lifted `real-path` gate item reads the hit gate's grade until
that reads VERIFIED. A
rehearsal or tabletop objective for an item decides over a MET or PARTIAL summary, a null or malformed one reads
UNVERIFIED, and a PARTIAL item without one reads UNVERIFIED; an objective naming an item outside the package's `items`
is listed as refused, and that item keeps its own source's grade. A package `check` reports blocked earns no VERIFIED.
Every grade read from a parsed run record is marked `run_record_graded` in the receipt, the MISSING of a record of
another package id or mode included; an absent record and one its owning judge refuses, which is never parsed, carry no
mark. A reviewer entry naming another revision than the inputs `revision` reads STALE, whatever invalidators its item
lists; otherwise its item copies its grade. Either way the item is marked reviewer-graded. A gate item reads VERIFIED
once its gate is lifted.
Dated evidence (a reviewer entry, a game-day run record, a runbook rehearsal) of an item with `max_age_days` demotes a
VERIFIED grade to STALE past that age on `date`, and to UNVERIFIED when it or the inputs carry no date or it postdates
`date`, keeping its identity and its reviewer or run-record mark; other evidence binds by revision and digest alone.
Aging decides before the `unjudged` demotion, so an aged unjudged record reads STALE.

The receipt holds the SHA-256 of the record, the inputs file, this script and each owning judge's script, the pins, each
piece of evidence's identity (for refused evidence the reason and the SHA-256 of each file read before it, and for the
acceptance receipt its own evidence identities, and for a GD-2 run record the rerun's seal digest, `run_status` and
`verdict` or the reason no rerun confirms it), per item its grade, reason and identity, per domain its unresolved
items, per class row its cells by kind (the worst of its citations by ORDER, EXCLUDED, or MISSING with the citations
that grade nothing, and the cited items marked `unjudged`) and, for a row delegated to the acceptance record, its
class verdict, the open gates with their
reasons, the lifted gates the evidence contradicts (a lifted `monitors`, `runbooks`, `gamedays` or `real-path` gate
whose LIFT_EVIDENCE items are unresolved, and the acceptance gate without an accepted receipt at the revision), the
exception register with each exception's declared fields and state and its `canonical` digest, `valid_until` and
`recommended_verdict`: NOT READY while a floor item is
unresolved, an unresolved item has no accepted exception, an authority role is null or a failure class is listed
`unmapped`; READY WITH EXPLICIT EXCEPTIONS when accepted exceptions cover every unresolved item; READY otherwise. An
exception is accepted only with every EXCEPTION_KEYS field named, an `expiry` on or after `date`, an unresolved
non-floor item, and the risk authority as its approver, apart from its risk owner and from the launch authority.
The approver equals the risk authority's text exactly, while the comparisons with the risk owner and with the launch
authority set case and surrounding space aside, so each comparison rejects a handle in doubt.
`valid_until` is an inclusive upper bound: the earliest accepted exception expiry or age limit of dated VERIFIED
evidence, null when neither applies; an item's invalidator, such as a new revision, ends the recommendation sooner and
returns the next wave to a full review. `ready` is true only for READY with no open or contradicted gate, and `judge`
exits 0 only then and 1 otherwise. It exits 2 and writes no receipt on a refused record, inputs file or committed
context, or a failed write, and a file already at `--output` then stays as it was. An `--output` is refused when it does
not resolve, when it names the record, the inputs file, a pinned file, this script, an owning judge's script, a file the
judge read for an inputs entry or a package, comparison or sizing file the acceptance inputs file names, and when it
lies inside a lane tree either file names. Any other `--output` at which an entry exists when the write is due is
refused too: the judge creates its receipt and replaces no file, so a rerun names a new path. That covers a file a
campaign names in turn (a samples file, a receipt or a raw artifact), which its owning judge alone opens; the operator
keeps `--output` apart from a path such a campaign names where no file exists. The receipt holds each
owning judge's script digest read at load, and the run is refused if one changed. The owning judges (OWNING) are the
scripts this process loads to grade evidence, through `acceptance.py` and through the hardware lane, and
`verify-receipts.py`, which the lane runner runs as a command. Beside them the receipt's owning judges hold, under
`gameday-judge`, the SHA-256 of its running image that the tool `gameday-judge` printed when RERUN's rerun started it,
or null where no tool printed one; the digest identifies the image that ran and is no proof of the revision, which
the tool's build from the checked checkout's sources binds. A lane's `judge_sha256` names `verify-receipts.py`
alone, and this list follows it: the checkers that command loads in its own process are outside both, and the check of
the checkout's tracked files binds them to the revision. The receipt is a recommendation, and its reader is the named
human who authorizes each writable wave in a separate artifact.
"""

import argparse
import bisect
import datetime
import functools
import hashlib
import html
import importlib.util
import io
import json
import os
import posixpath
import re
import selectors
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
import tokenize
import unicodedata
import urllib.parse
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
RECORD = ROOT / "verification/readiness/failover.json"
SPEC = importlib.util.spec_from_file_location("acceptance", HERE / "acceptance.py")
if SPEC is None or SPEC.loader is None:
    raise SystemExit("scripts/acceptance.py cannot be loaded")
acc = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(acc)
mf, gate = acc.mf, acc.gate
Refusal, FAULTS = acc.Refusal, acc.FAULTS


def parse(data, what):
    """`data` decoded as JSON with every object's keys distinct, or this module's Refusal naming `what`."""
    try:
        return acc.rp.parse(data, what)
    except acc.rp.Refusal as error:
        raise Refusal(str(error)) from error


KEYS = {"record", "version", "parent", "pins", "kinds", "gates", "sources", "classes", "items", "floors", "waves",
        "authority", "unmapped"}
PARENT_KEYS = {"digest", "specification", "plan"}
KINDS = (*mf.EVIDENCE, "staging", "rehearsal", "review")
PLAN_KEYS = {"issue", "body_sha256"}
GATE_KEYS = {"owner", "lifts_when", "lifted"}
GATES = ("end-contract", "store-qualification", "real-path", "suffix-damage", "platform-row", "acceptance",
         "trace-replay", "models", "simulation", "monitors", "runbooks", "gamedays", "hardware-multi-shard",
         "fis-multi-attach", "attach-slots", "deploy-gate", "budgets", "authority", "evidence-age")
PINS = {"acceptance_sha256": (acc.RECORD.relative_to(ROOT).as_posix(), None),
        "hardware_profiles_sha256": (gate.MANIFEST.relative_to(ROOT).as_posix(), None),
        "fis_profiles_sha256": ("scripts/fis-profiles.json", None),
        "gamedays_sha256": ("verification/readiness/gamedays.json", "gamedays"),
        "runbooks_sha256": ("docs/runbooks/failover/index.json", "runbooks"),
        "alarms_sha256": ("crates/kestrike/src/failover/report/alarms.json", "monitors")}
OWNER_INPUTS = ("budgets", "authority", "evidence-age")
PLATFORM = "aarch64-r8gb-"
HARDWARE = ("platform-row", "real-path", "hardware-multi-shard", "fis-multi-attach")
END = "preserve-p4-retention-proposed"
DEFERRED = {"hardware-multi-shard": "#255 defers the multi-shard hardware cells and this check holds no rule that "
                                    "judges them",
            "fis-multi-attach": "#255 defers the two-role fault-injection episode and this check holds no rule that "
                                "judges it"}
FAILURE_CLASSES = tuple(f"FC{n}" for n in range(1, 13))
REQUIREMENT = re.compile(r"(#120 )?R([1-9]|1[0-2])")
CLASS_KEYS = {"meaning", "failure_class", "requirement", "delegated", "evidence", "excluded"}
NAME = re.compile(r"[a-z0-9]+(-[a-z0-9]+)*")
DELEGATE = "acceptance"
GAMEDAY = "gameday"
RECORD_LIMIT = 1 << 20
DELEGATED_FAILURE_CLASSES = {"host-loss": "FC2", "same-host-restart": "FC1", "controller-reset": "FC1",
                             "process-kill": "FC1", "actual-volume-loss": "FC8"}
DOMAINS = ("scope-and-support", "slos-and-failure-semantics", "observability", "capacity-and-quotas",
           "change-and-compatibility", "dependencies", "overload-and-client-behavior", "degraded-modes",
           "data-protection", "security", "runbooks-and-training", "performance", "resilience-tests",
           "launch-execution")
ITEM_KEYS = {"id", "domain", "class", "requirement", "criterion", "kind", "source", "applicability", "invalidators",
             "max_age_days", "floor", "gap_owner"}
FLOORS = ("activation", "safety", "retention", "wave-halt", "safety-alarms")
ACTIVATION = {"end-contract": "review", "store-qualification": "store", "real-path": "hardware",
              "suffix-damage": "review"}
FLOOR_ITEMS = {"wave-halt": {"wave-halt": "staging"},
               "safety-alarms": {"safety-alarm-routing-staging": "staging",
                                 "safety-alarm-routing-production": "review"}}
INVALIDATORS = {"revision": "a release revision other than the one the evidence ran on",
                "manifest": "a change to scripts/hardware-profiles.json or scripts/fis-profiles.json",
                "catalog": "a change to verification/obligations.json or to the alarm catalog",
                "runbook": "a change to a runbook file or to the runbook index",
                "format": "a change to the on-volume or wire format set",
                "incident": "a production incident in the item's domain",
                "guardrail": "a game-day guardrail that fired or changed",
                "policy": "a change to the owner's policy or to state outside the repository: the on-call roster, a "
                          "production route, a provider quota or a vendor contact"}
JOB_KINDS = {**dict.fromkeys(("quint", "tlc", "kani", "verus", "loom", "genmc", "rc11", "sweep"), "model"),
             **dict.fromkeys(("workspace", "long-run", "campaigns", "search", "search-nightly"), "simulation")}
ROLES = ("launch", "risk")
AUTHORIZATION = ["readiness_receipt_sha256", "exception_register_sha256", "release", "az", "color", "decision",
                 "valid_until", "authority"]
INDEX = {"index": "failover-runbooks", "version": 2}
SECTION_KEYS = {"anchor", "sources"}
SOURCE_KEYS = {"path", "symbol"}
ACTION_KEYS = {"path", "symbol", "sha256"}
ENTRY_KEYS = {"id", "file", "kind", "actions", "alarms", "status", "verified_sha256", "verified_revision", "rungs",
              "paths", "limitations", "rehearsal"}
SHARED = ("actions", "status", "verified_sha256", "verified_revision", "rungs", "paths", "limitations", "rehearsal")
STATUSES = ("DRAFT", "VERIFIED", "VERIFIED WITH LIMITATIONS")
RUNGS = ("tabletop", "isolated-live", "game-day")
REHEARSAL_KEYS = {"record_sha256", "executor", "author", "date", "result"}
RESULTS = ("MET", "PARTIAL", "NOT_MET", "INVALID")
VERIFIED = {"VERIFIED": False, "VERIFIED WITH LIMITATIONS": True}
DATE = re.compile(r"[0-9]{4}-[0-9]{2}-[0-9]{2}")
SEVERITIES = ("page", "ticket")
GAMEDAY_MODES = {"GD-1": "rehearsal", "GD-2": "causal", "GD-3": "causal", "GD-4": "causal", "GD-5": "rehearsal",
                 "GD-6": "causal", "GD-7": "causal", "GD-8": "causal", "GD-9": "causal", "GD-10": "causal",
                 "GD-11": "tabletop", "GD-12": "rehearsal", "GD-13": "rehearsal", "GD-14": "rehearsal"}
GAMEDAYS = tuple(GAMEDAY_MODES)
GAMEDAY_KEYS = {"id", "mode", "class", "claim", "not_claimed", "hypothesis", "injection", "oracle", "guardrail",
                "restoration", "prerequisites", "runbooks", "items", "judge"}
BUDGETS = {"planned-handoff-dark-time": "s", "fresh-host-recovery-time": "s", "re-enrollment-drain": "s",
           "origin-load": "requests/s", "alarm-delivery-time": "s"}
GAMEDAY_BOUNDS = {"GD-1": {("planned-handoff-dark-time", "planned-handoff-staging"),
                           ("re-enrollment-drain", "planned-handoff-staging")},
                  "GD-2": {("origin-load", "host-loss-multi-shard-staging"),
                           ("re-enrollment-drain", "host-loss-multi-shard-staging")},
                  "GD-3": {("fresh-host-recovery-time", "owner-standby-loss-staging"),
                           ("re-enrollment-drain", "owner-standby-loss-staging")},
                  "GD-5": {("origin-load", "az-loss-return-staging")},
                  "GD-7": {("re-enrollment-drain", "control-plane-outage-staging"),
                           ("re-enrollment-drain", "reconciler-stop-staging")},
                  "GD-14": {("alarm-delivery-time", "paging-route-drill-staging")}}
GAMEDAY_ACTIONS = {"GD-8": "aws:ebs:pause-volume-io"}
RUNBOOK_INDEX = "runbook index"
GAMEDAY_PREREQUISITES = {"GD-1": 11, "GD-2": 6, "GD-3": 7, "GD-4": 5, "GD-5": 6, "GD-6": 7, "GD-7": 6, "GD-8": 8,
                         "GD-9": 5, "GD-10": 6, "GD-11": 4, "GD-12": 9, "GD-13": 11, "GD-14": 4}
GAMEDAY_SAFETY = {"GD-1": ["planned-handoff-staging-safety"], "GD-2": ["host-loss-multi-shard-staging-safety"],
                  "GD-3": ["owner-standby-loss-staging-safety"], "GD-4": ["partition-loss-staging-safety"],
                  "GD-5": ["az-loss-return-staging-safety"], "GD-6": ["store-outage-staging-safety"],
                  "GD-7": ["control-plane-outage-staging-safety", "reconciler-stop-staging-safety"],
                  "GD-8": ["volume-impairment-hold-staging-safety"], "GD-10": ["attach-slots-exhausted-staging-safety"],
                  "GD-12": ["deploy-restart-staging-safety"], "GD-13": ["rollback-refusal-staging-safety"]}
MODE_KINDS = {"causal": "staging", "rehearsal": "staging", "tabletop": "rehearsal"}
RESTORATIONS = ("automatic", "persistent-manual", "destructive")
HOST_STOPS = ("GD-2", "GD-3", "GD-4", "GD-5", "GD-7", "GD-10", "GD-12", "GD-13")
HOST_GUARD = ["any generation change", "any CreateVolume by the reconciler principal"]
TBD = "TBD - BLOCKS EXECUTION"
STANDING = {"monitors": "this check judges the alarm rows' basis only; the judge grades the controls, clean twins "
                        "and routes from the observability and safety-alarms items",
            "runbooks": "this check holds no inventory of operator actions, so the coverage of operator procedures "
                        "(item operator-procedures) is judged outside it",
            "gamedays": "this check judges the catalog's definitions only; the judge grades the run records, which "
                        "stay outside the repository, and a package whose `judge` is null never reads VERIFIED, so "
                        "the gate's lift is contradicted until each package that grades an applicable item has an "
                        "owning judge"}
STANDING_PINS = {opens: key for key, (_, opens) in PINS.items() if opens in STANDING}
ENVELOPE = {"version": 1, "section": "readiness"}
FIS_ENVELOPE = {"version": 1, "section": "fis"}
JUDGE_SHA256 = hashlib.sha256(gate.read_file(__file__, "judge")).hexdigest()
# The scripts `owning_digests` hashes for the receipt's owning judges.
OWNING = ("acceptance.py", "verify-receipts.py", "hit-gate.py", "hardware-lane.py", "recovery-packages.py",
          "measurement-frame.py", "sizing-worksheet.py", "reproduce-test.py", "select-tests.py")


def owning_digests():
    """The SHA-256 of each owning judge's script, read now."""
    return {name: hashlib.sha256(gate.read_file(HERE / name, name)).hexdigest() for name in OWNING}


OWNING_SHA256 = owning_digests()
INPUT_KEYS = {"revision", "date", "acceptance", "lanes", "hit_gate", "fis", "gamedays", "runbooks", "reviews",
              "exceptions"}
# Each `gamedays` entry holds GAMEDAY_INPUT_KEYS; the RERUN entry adds RERUN_KEYS for its rerun.
GAMEDAY_INPUT_KEYS = {"id", "package_sha256", "catalog_sha256", "record"}
RERUN, RERUN_KEYS = "GD-2", {"seal_sha256", "evidence"}
GAMEDAY_TOOL = "gameday-judge"
GAMEDAY_COMMAND = ("bash", str(HERE / "tool.sh"))
IMAGE_LINE = re.compile(rb"sha256 ([0-9a-f]{64})\n")
REFUSAL_LINE = re.compile(r"gameday-judge: (.*); no record written", re.DOTALL)
REFUSAL_START = re.compile(r"^gameday-judge: ", re.MULTILINE)
GAMEDAY_JUDGES = {RERUN: GAMEDAY_TOOL}
if not all(name in (*OWNING, GAMEDAY_TOOL) for name in GAMEDAY_JUDGES.values()):
    raise SystemExit("an owning judge of a game-day package is not a key of the receipt's owning judges: a package "
                     "names its owning judge by that key")
GRADES = ("VERIFIED", "FAILED", "STALE", "MISSING", "UNVERIFIED", "NOT APPLICABLE")
REVIEW_GRADES = GRADES[:-1]
ORDER = ("VERIFIED", "NOT APPLICABLE", "UNVERIFIED", "MISSING", "STALE", "FAILED")
RESOLVED = ("VERIFIED", "NOT APPLICABLE")
CELL_GRADES = {"pass": "VERIFIED", "fail": "FAILED", "inconclusive": "UNVERIFIED", "unrun": "MISSING"}
HIT_GRADES = {"pass": "VERIFIED", "fail": "FAILED", "handoff": "FAILED", "inconclusive": "UNVERIFIED"}
VERDICT_GRADES = {(True, "HELD"): "VERIFIED", (True, "DISPROVEN"): "FAILED", (True, "INCONCLUSIVE"): "UNVERIFIED",
                  (False, "MET"): "VERIFIED", (False, "NOT_MET"): "FAILED",
                  (False, "INCONCLUSIVE"): "UNVERIFIED", (False, "INVALID"): "MISSING"}
REVIEW_KEYS = {"item", "reviewer", "revision", "date", "artifact_sha256", "grade", "reason"}
EXCEPTION_KEYS = {"item", "reason", "risk_owner", "approver", "expiry", "compensating_control"}
PRESERVATION, REAL_PATH = "suffix-damage", "real-path"
LIFT_EVIDENCE = {"gamedays": lambda name, i: (i["source"] or "").startswith(f"{GAMEDAY}:"),
                 "monitors": lambda name, i: i["domain"] == "observability" or i["floor"] == "safety-alarms",
                 "runbooks": lambda name, i: name == "operator-procedures"
                 or (i["source"] or "").startswith("runbook:"),
                 REAL_PATH: lambda name, i: i["source"] == "hit-gate"}
DATED = (f"{GAMEDAY}:", "runbook:")
FIS_DOUBTS = ("quarantine", "custody_unknown", "fault_end_unconfirmed")
# The observer role under which `scripts/fis-controller.py` appends its fault-start and fault-end marks.
FIS_ROLE = "fis"
RUN_TEXTS = ("id", "mode", "revision", "run_status", "verdict", "package_sha256", "catalog_sha256", "executor",
             "author")
text, texts = mf.text, mf.texts
RUNBOOKS = "docs/runbooks/failover/"
SLUG = re.compile(r"[A-Za-z0-9][A-Za-z0-9_-]*")
FENCE = re.compile(r" {0,3}(`{3,}|~{3,})(.*)")
COMMENT = re.compile(r" {0,3}<!--")
LINE_END = re.compile(r"\r\n?|\n")
EFFECT = "Highest effect and overlays"
HEADER = ("| Row | Content |", "| --- | --- |")
HEADER_ROWS = ("Owner", "Revision", "Status", "Outcome", "Applies to / excludes", "Entry conditions", "Global abort",
               "Required access", "Decision authority", EFFECT, "Execution ownership", "Verification", "Escalation",
               "Entry points", "Evidence")
HEADER_ROW = re.compile(r"\| ([A-Za-z][A-Za-z /]*) \|[^<]*")
MILD_ROW = re.compile(r"\| Highest effect and overlays \| (?:READ-ONLY|REVERSIBLE)(?![A-Za-z0-9-])"
                      r"[A-Za-z0-9 ,;()-]* \|")
UNSEEN = re.compile(r"[\x00-\x09\x0b-\x1f\x7f]")
BLANKS = re.compile(r"[\t\x0c]")
DESTINATION = r"""[^\s()<>"'\\%&]*"""
UNSHOWN = rf"(?<=\])\({DESTINATION}\)|[*_~`\[\]]"
CLOSED = r"""<a[ \t\f]+(?:id|name)="[^"&\0<>]+"[ \t\f]*>[ \t]*</a>"""
QUOTED = r"[\r\n](?:[ \t]*>)*"
RISKY = re.compile("|".join(rf"(?:[^\S\r\n]|-|{QUOTED}|{UNSHOWN}|{CLOSED})*".join(rf"(?:{UNSHOWN})*".join(word)
                                                                                for word in words)
                            for words in (("irreversible",), ("high", "blast", "radius"))), re.I)
INLINE = re.compile(r"\[[^\[\]\\`<>&]*\]\([A-Za-z0-9._/#-]*\)")
MARKUP = re.compile(r"<!--.*?-->|<[^<>\n]*>|[*_~`]")
LINKED = re.compile(UNSHOWN)
LIVE = ("isolated-live", "game-day")
README = RUNBOOKS + "README.md"
TARGET = r"([^][()\s<>]{0,300}?README\.md)(?:#([^)\s<>\\]{0,300}))?"
CITES = re.compile(rf"(?:\]\(|^ {{0,3}}\[[^\]\n]{{0,300}}\]:[ \t]*)(?:<{TARGET}(>)?|{TARGET}([)\s]|\Z)?)", re.M)
CITED = re.compile(r"(?:\./)*README\.md")
WORD = re.compile(r"[A-Za-z0-9_-]+")
ESCAPED = r"\\[!-/:-@\[-`{-~]"
FRAGMENT = re.compile(rf"(?:(<)[^\s<>#]{{0,300}}?)?README\.md[^\s<>#]*#(?(1)((?:[^<>\n\\]|{ESCAPED})*)|(\S*))")
ENCLOSING = re.compile(rf"{ESCAPED}|[()]")
SPELLED = re.compile(rf"({ESCAPED})|&#?[0-9A-Za-z]+;")
SPAN = re.compile(r"(?<![`\\])(`+)(?!`)(?:.*?[^`])?\1(?!`)")
RUN = re.compile(r" {0,3}(?:`{3,}[^`]*|~{3,}.*)")
ANCHORED = rf" {{0,3}}(?:(?:>(?: |(?! ))|[-+*] |[0-9]{{1,9}}[.)] ) {{0,3}})*{CLOSED}"
LED = re.compile(ANCHORED)
GUIDE = re.compile(r"RB-route-[A-Za-z0-9][A-Za-z0-9_-]*\.md")
TAGGED = re.compile(rf"(?:{ANCHORED}|<!--(?:(?!-->).)*-->)?[^<]*")
BARE = re.compile(rf"(?:{ANCHORED})?(?:[^<\]!]|\](?![\[(])|\]\({DESTINATION}\)|!(?!\[))*")
OTHER = re.compile(rf"\]\[|!\[|\]\((?!{DESTINATION}\))")
ODD = re.compile(rf"<|{OTHER.pattern}")
INSET = re.compile(r"[^`]`{3}|[^~]~{3}")
ADDRESS = re.compile(r"(?:://|www\.)[^ \t\n\v\f\r]*\Z", re.I)
FOOTNOTE = re.compile(r"\[\^[^\]]*\Z")
LIFTED = re.compile(r"[ \t]*(?:(?:>|[-+*]|[0-9]{1,9}[.)])[ \t]*)*#{1,6}(?=[ \t]|$)")
UNDERLINE = re.compile(r"(?:[ \t]*>)*[ \t]*(?:=+|-+)[ \t]*")
WORDED = re.compile(r""" {0,3}#{1,6}(?:[ \t]+(?:[A-Za-z0-9.,;()/'"?#-]|:(?=[ \t]|$)| (?=[^ \t]))*)?[ \t]*""")
ANCHORS_ONLY = re.compile(r"(?: {0,3}(?:>(?: |(?! ))|[-+*] |[0-9]{1,9}[.)] ))*[ \t]*"
                          r"(?:<a[ \t\f][^<>]*>[ \t]*(?:</a>[ \t]*)?)*")
LINK = re.compile(r"!?\[([^\[\]]*)\]\([^()]*(?:\([^()]*\)[^()]*)*\)")
TAG = re.compile(r"""<!--.*?-->|<(?:[^<>"'\n]|"[^"\n]*"|'[^'\n]*')*>""")
SPANNING = re.compile(r"<!--.*?-->|<[^<>]*>", re.S)
QUOTING = re.compile(r"""<(?!!--)(?:[^<>"']|"[^"]*"|'[^']*')*>""")
UNLETTERED = r"(?:\]\((?:[^()\n]|\([^()\n]*\))*\)|\]\[[^\]\n]*\]|[^A-Za-z0-9\s<\].]|\](?![(\[]))"
EXTENSION = re.compile(rf"\.{UNLETTERED}*(?:r{UNLETTERED}*s|p{UNLETTERED}*y|(?:[rp]{UNLETTERED}*)?\][(\[])")
DEFINED = r"^[ \t>*+-]*(?:[0-9]{1,9}[.)][ \t]+)?\[[^\]]+\]:[ \t]*"
LOCAL = re.compile(rf"\]\(({DESTINATION})\)|{DEFINED}(\S+)")
OPENED = re.compile(r"\](?:\(|:)[ \t]*$")
SOURCE = re.compile(r"(?<![\w.-])(?:\.{1,2}/)*([\w.-]+(?:/[\w.-]+)+\.(?:rs|py))(?=\.*(?:[^\w./-]|\Z))",
                    re.ASCII)
INPUT_LIMIT = 1 << 20
JSON_SPACE = re.compile(r"[ \t\n\r]*")
HEADING = re.compile(r" {0,3}#{1,6}(?=[ \t]|$)")
LEADING = re.compile(r'(?: {0,3}(?:>(?: |(?! ))|[-+*] |[0-9]{1,9}[.)] ))* {0,3}<a[ \t\f]+(?:id|name)="([^"&\0]+)"'
                     r"""(?:[ \t\f]+[A-Za-z_:][\w.:-]*(?:[ \t\f]*=[ \t\f]*(?:[^\s"'=<>`]+|'[^']*'|"[^"]*"))?)*"""
                     r"[ \t\f]*/?>", re.ASCII)


def filled(value):
    """Whether `value` is a string holding a character other than whitespace."""
    return isinstance(value, str) and bool(value.strip())


def need(condition, message, what="readiness record"):
    acc.need(condition, message, what)


def pinned_files():
    """The bytes of each file PINS names. An absent always-pinned file is refused. An optional one, a file this check
    owns, reads None only when the link-free walk of `open_beneath` reaches a component of its path that nothing
    stands at; otherwise it is read through `open_beneath` and holds at most INPUT_LIMIT bytes, so a link at any
    component of its path, a dangling one included, is refused."""
    return {key: gate.read_file(ROOT / path, path) if opens is None else optional_file(ROOT, path)
            for key, (path, opens) in PINS.items()}


def optional_file(root, path):
    """The bytes of the optional pinned file at the relative `path` under `root`, or None when it is absent: when
    the walk of `open_beneath` reaches a component nothing stands at. A Refusal for a link or another entry that
    is no regular file at the path."""
    try:
        opened = open_beneath(root, path)
    except FileNotFoundError:
        return None
    if opened is None:
        raise Refusal(f"optional pinned file {path} is no regular file in its own spelling: a link or another entry "
                      "stands at its path")
    return gate.read_open(*opened, path, INPUT_LIMIT)


def open_beneath(root, path):
    """A descriptor of the regular file that the relative `path` names under `root`, with the path `root / path`, or
    None. The walk opens `root`, then each component of `path` on the descriptor of the directory above it, following
    no link, so every byte comes from the entry that stood in its opened parent, and a link put in place of a
    component at any time supplies none. `path` is in its own spelling: its components, split on `/`, are neither
    empty nor `.` nor `..`. FileNotFoundError when nothing stands at a component the walk reaches; None for every
    other failure (a link, a parent component that is no directory, a last component that is no regular file), with
    every descriptor closed."""
    parts = path.split("/") if isinstance(path, str) else [""]
    if any(part in ("", ".", "..") for part in parts):
        return None
    flags, folder = os.O_RDONLY | os.O_CLOEXEC | os.O_NOFOLLOW, None
    try:
        folder = os.open(root, os.O_RDONLY | os.O_CLOEXEC | os.O_DIRECTORY)
        for part in parts[:-1]:
            below = os.open(part, flags | os.O_DIRECTORY, dir_fd=folder)
            os.close(folder)
            folder = below
        descriptor = os.open(parts[-1], flags | os.O_NONBLOCK, dir_fd=folder)
    except FileNotFoundError:
        raise
    except (OSError, ValueError):
        return None
    finally:
        if folder is not None:
            os.close(folder)
    if not stat.S_ISREG(os.fstat(descriptor).st_mode):
        os.close(descriptor)
        return None
    return descriptor, root / path


def pin_digests(pins, files):
    """Yield each key of PINS, in PINS order, with the value its pin holds when it agrees with `files`, the bytes
    `pinned_files` read: None for a pin that reads null, and otherwise the SHA-256 of the bytes of the file PINS
    names for it. Refuse pins keyed other than PINS, a null pin of an always-pinned file and a pin naming an absent
    file, each when the walk reaches it. `check` compares each pin with the value yielded and `pin` writes it, so
    both take a pin's digest from here."""
    need(isinstance(pins, dict) and set(pins) == set(PINS), f"pins are not {sorted(PINS)}")
    for key, (path, opens) in PINS.items():
        value, data = pins[key], files[key]
        if value is None:
            need(opens is not None, f"pin {key} is null: {path} is always pinned")
            yield key, None
            continue
        need(data is not None, f"pin {key} names {path}, which is absent")
        yield key, hashlib.sha256(data).hexdigest()


def check_pins(record, ctx):
    """Refuse a pin other than its file's bytes, a pin naming an absent file and a null pin of an always-pinned file."""
    pins = record["pins"]
    for key, digest in pin_digests(pins, ctx["files"]):
        need(digest == pins[key], f"pin {key} is not the SHA-256 of {PINS[key][0]}")


def members(text, at):
    """Yield each member of the JSON object that opens at `text[at]` as its key and the span [start, end) of its
    value's text. `text` is JSON that `parse` admits, so each key is followed by a colon and each value by a comma
    or the closing brace, with JSON whitespace between them."""
    decoder = json.JSONDecoder()
    at = JSON_SPACE.match(text, at + 1).end()
    while text[at] != "}":
        key, at = decoder.raw_decode(text, at)
        start = JSON_SPACE.match(text, JSON_SPACE.match(text, at).end() + 1).end()
        _, end = decoder.raw_decode(text, start)
        yield key, start, end
        at = JSON_SPACE.match(text, end).end()
        if text[at] == ",":
            at = JSON_SPACE.match(text, at + 1).end()


def pin_spans(text):
    """The span of each pin's value in `text`, the JSON text of a record whose top-level `pins` is an object: pin
    key -> [start, end)."""
    (at,) = (start for key, start, _ in members(text, text.index("{")) if key == "pins")
    return {key: (start, end) for key, start, end in members(text, at)}


def pinned(data, files):
    """The text of the readiness record `data` with each pin at the value `pin_digests` yields for it over `files`
    (`pinned_files`), and the pins that changed with their new values, in PINS order. Only the text of a changed
    pin's value is replaced, so every other byte of the record stands as it was, key order and layout included. A
    null pin yields null and so never changes. Refuses what `parse` and `pin_digests` refuse, a record that holds a
    byte outside ASCII (the write encodes text as the process's locale does, and ASCII is what every locale writes
    as the same bytes), and a result that does not decode to the record with those pins and no other change."""
    record = parse(data, "readiness record")
    pins = record.get("pins") if isinstance(record, dict) else None
    digests = dict(pin_digests(pins, files))
    need(data.isascii(), "the record holds a byte outside ASCII, which `pin` would write in the locale's encoding")
    text = data.decode("ascii")
    spans = pin_spans(text)
    changed = {key: digest for key, digest in digests.items() if digest != pins[key]}
    # The last span is replaced first, so the spans before it still name their values.
    for key in sorted(changed, key=spans.get, reverse=True):
        start, end = spans[key]
        text = text[:start] + json.dumps(changed[key]) + text[end:]
    need(parse(text, "readiness record") == {**record, "pins": digests}, "`pin` would change the record outside "
         "its pins' values")
    return text, changed


def contradictions(record, ctx, judged):
    """Gate id -> the reasons lifting it contradicts the evidence the repository holds, for each gate whose lifting
    condition the repository records. `judged` maps each gate the record and catalog rules judge to the reasons they
    found, and an empty list leaves the gate uncontradicted. The other lifts are reviewed diffs of the record."""
    found = {}

    def add(name, why):
        found.setdefault(name, []).append(why)

    open_gates, document = ctx["acceptance_gates"], ctx["document"]
    on_end = [case for case in ctx["end_cases"] if case in ctx["quint_blocked"]]
    if on_end:
        add("end-contract", f"{len(on_end)} cases of obligation {END} stay blocked in verification/quint/expected.json")
    if mf.COLUMNS["store"] in open_gates:
        add("store-qualification", f"acceptance.py check lists the store gate {mf.COLUMNS['store']!r}")
    qualification = document["qualification"]
    for item in ctx["hit_gate_open"]:
        add("real-path", f"the manifest's hit-gate qualification is open: {item}")
    if open_gates:
        add("acceptance", f"acceptance.py check lists {len(open_gates)} open gates, so no receipt is accepted")
    if "trace-replay" in ctx["acceptance"]["unrun"]:
        add("trace-replay", "the acceptance record lists trace-replay as an unrun domain")
    preservation = qualification["preservation"]
    if preservation["qualified"] is not True:
        add("suffix-damage", f"preservation {preservation['obligation']} is unqualified")
    rows = [name for name, row in document["platforms"].items()
            if name.startswith(PLATFORM) and row.get("machine") == "aarch64" and row.get("supported") is True]
    if not rows:
        for name in HARDWARE:
            add(name, f"no {PLATFORM}* platform row of machine aarch64 reads supported: true")
    elif not any(document["profiles"][qualification["profile"]]["platforms"].get(name) == "runs" for name in rows):
        add("real-path", f"profile {qualification['profile']} reads runs on no supported {PLATFORM}* row")
    for name, why in DEFERRED.items():
        add(name, why)
    for key, (path, opens) in PINS.items():
        if opens is None:
            continue
        if record["pins"][key] is None:
            exists = " although the file exists" if ctx["files"][key] is not None else ""
            add(opens, f"pin {key} is null, so the record pins no {path}{exists}")
            found[opens] += judged.get(opens, [])
        else:
            found[opens] = found.get(opens, []) + judged[opens]
    for key in OWNER_INPUTS:
        found[key] = judged[key]
    return {name: why for name, why in found.items() if why}


def check_gates(record, ctx, judged):
    """Refuse a malformed gate map or a contradicted lift; return gate id -> its contradictions, in GATES order."""
    gates = record["gates"]
    need(isinstance(gates, dict) and list(gates) == list(GATES), f"gates are not {list(GATES)}, in order")
    for name, g in gates.items():
        need(isinstance(g, dict) and set(g) == GATE_KEYS and filled(g["owner"]) and filled(g["lifts_when"])
             and isinstance(g["lifted"], bool), f"gate {name} is not {sorted(GATE_KEYS)} with text owner and "
             "lifts_when and a boolean lifted")
    found = contradictions(record, ctx, judged)
    for name, whys in found.items():
        need(not gates[name]["lifted"], f"gate {name} is lifted while {'; '.join(whys)}")
    return {name: found[name] for name in GATES if name in found}


def gameday_kind(package, ctx):
    """The evidence kind the validated game-day package `package` produces, its mode's in MODE_KINDS, or None when the
    catalog lacks it."""
    entry = (ctx["packages"] or {}).get(package)
    return entry and MODE_KINDS[entry["mode"]]


def one_home(name, cite, ctx):
    """Refuse a citation that names no source and item, or whose source the acceptance record names or whose item is
    a catalog record or package id it cites, so one receipt keeps one home; return the citation's source."""
    source, _, item = cite.partition(":")
    need(filled(source) and filled(item), f"class {name} cites {cite!r}, which names no source and item")
    need(not any(ch.isspace() for ch in cite), f"class {name} cites {cite!r}, which holds whitespace")
    acceptance_sources, receipt_ids = ctx["acceptance_cited"]
    need(source not in acceptance_sources and item not in receipt_ids, f"class {name} cites {cite}, whose receipt "
         f"has two homes: the acceptance record cites {source if source in acceptance_sources else item}")
    return source


def check_citation(name, kind, cite, record, ctx):
    """Refuse one citation of a row of its own; return the source it names."""
    source = one_home(name, cite, ctx)
    item = cite.partition(":")[2]
    need(source != DELEGATE, f"class {name} cites {cite}: only a row delegated to the acceptance record cites it")
    need(source == GAMEDAY or item.upper() not in GAMEDAYS, f"class {name} cites {cite}: only "
         f"{GAMEDAY}:<GD-n> cites a game-day package")
    if source == GAMEDAY:
        found = gameday_kind(item, ctx)
        need(found is not None, f"class {name} cites {cite}, which names no package of the game-day catalog")
    else:
        found = record["sources"].get(source, {}).get("kind")
        need(found is not None, f"class {name} cites {cite}, whose source {source} is not in the source table")
    need(found == kind, f"class {name} cites {found} source {source} under {kind}: a kind cell credits only its own "
         "evidence kind")
    return source


def check_class(name, c, record, ctx):
    """Refuse a malformed class row; return the names of the readiness sources it cites."""
    need(isinstance(c, dict) and set(c) == CLASS_KEYS, f"class {name} keys are not {sorted(CLASS_KEYS)}")
    need(filled(c["meaning"]), f"class {name} meaning is no text")
    fc, requirement, delegated = c["failure_class"], c["requirement"], c["delegated"]
    named = fc in FAILURE_CLASSES and requirement is None
    evidenced = fc is None and isinstance(requirement, str) and bool(REQUIREMENT.fullmatch(requirement))
    need(named or evidenced, f"class {name} holds neither a failure class FC1 to FC12 with a null requirement nor a "
         "null failure class with a requirement R1 to R12 or #120 R1 to R12")
    need(delegated is None or filled(delegated), f"class {name} delegate is neither null nor a text")
    evidence, excluded = c["evidence"], c["excluded"]
    need(isinstance(evidence, dict) and set(evidence) <= set(KINDS) and all(texts(v) for v in evidence.values()),
         f"class {name} evidence is no distinct non-empty citation list per kind of {list(KINDS)}")
    need(isinstance(excluded, dict) and set(excluded) <= set(KINDS) and all(
        isinstance(v, dict) and set(v) == {"reason", "owner"} and filled(v["reason"]) and filled(v["owner"])
        for v in excluded.values()), f"class {name} exclusions are not a {{reason, owner}} of text per kind of "
         f"{list(KINDS)}")
    both = sorted(set(evidence) & set(excluded))
    need(not both, f"class {name} both cites and excludes {both}")
    need("staging" in evidence or "staging" in excluded, f"class {name} has neither a staging citation nor a written "
         "staging exclusion")
    if delegated is not None:
        # The one-home rule names a receipt's second home before the delegation rules below refuse the citation.
        for cite in (cite for cites in evidence.values() for cite in cites if cite != f"{DELEGATE}:{name}"):
            one_home(name, cite, ctx)
    if delegated == DELEGATE:
        need(name in ctx["acceptance"]["classes"], f"class {name} is delegated to the acceptance record, which holds "
             "no such class")
        bound = DELEGATED_FAILURE_CLASSES[name]
        need(fc == bound, f"class {name} is delegated to the acceptance record, whose {name} class evidences {bound}, "
             f"and names {fc}")
        need(evidence == {kind: [f"{DELEGATE}:{name}"] for kind in mf.EVIDENCE}, f"class {name} is delegated to the "
             f"acceptance record and cites anything but {DELEGATE}:{name} under each of {list(mf.EVIDENCE)}")
        return set()
    if delegated is not None:
        need(not evidence and set(excluded) == set(KINDS), f"class {name} is delegated to {delegated} and cites "
             "evidence or leaves a kind unexcluded")
        return set()
    need(fc is None or set(excluded) != set(KINDS), f"class {name} names {fc} and excludes every kind, so no evidence "
         "of its own can stand behind it")
    return {check_citation(name, kind, cite, record, ctx) for kind, cites in evidence.items() for cite in cites}


def check_classes(record, ctx):
    """Refuse a malformed source table, class table or failure-class map; return the report's class sections."""
    sources, classes, unmapped = record["sources"], record["classes"], record["unmapped"]
    acceptance_classes = ctx["acceptance"]["classes"]
    if set(DELEGATED_FAILURE_CLASSES) != set(acceptance_classes):
        raise Refusal(f"readiness.py binds failure classes to the acceptance classes "
                      f"{sorted(DELEGATED_FAILURE_CLASSES)}, and the acceptance record holds "
                      f"{sorted(acceptance_classes)}")
    acceptance_sources, _ = ctx["acceptance_cited"]
    need(isinstance(sources, dict), "sources is no map of sources")
    for name, s in sources.items():
        need(isinstance(s, dict) and set(s) == {"kind", "owner", "evidence"} and s["kind"] in KINDS
             and filled(s["owner"]) and filled(s["evidence"]), f"source {name} is not {{kind, owner, evidence}} "
             f"with a kind of {list(KINDS)} and text owner and evidence")
    need(GAMEDAY not in sources, f"source {GAMEDAY} names the game-day catalog")
    need(isinstance(classes, dict) and classes, "classes is no non-empty map of class rows")
    misnamed = sorted(name for name in [*sources, *classes] if not NAME.fullmatch(name))
    need(not misnamed, f"names {misnamed} are not lowercase words joined by hyphens")
    # The cited-by-no-class rule below also refuses a reserved source; this rule names the reservation first.
    reserved = sorted(set(sources) & (acceptance_sources | {DELEGATE}))
    need(not reserved, f"sources {reserved} are named like the acceptance record or one of its sources")
    cited = set().union(*(check_class(name, c, record, ctx) for name, c in classes.items()))
    need(set(sources) <= cited, f"sources {sorted(set(sources) - cited)} are cited by no class")
    delegated_rows = {name for name, c in classes.items() if c["delegated"] == DELEGATE}
    need(delegated_rows == set(acceptance_classes), f"the rows delegated to the acceptance record are not its classes "
         f"{sorted(acceptance_classes)}")
    need(isinstance(unmapped, dict) and set(unmapped) <= set(FAILURE_CLASSES) and all(map(filled, unmapped.values())),
         "unmapped is no reason per failure class")
    rows_by_fc = {fc: [name for name, c in classes.items() if c["failure_class"] == fc] for fc in FAILURE_CLASSES}
    missing = [fc for fc in FAILURE_CLASSES if not rows_by_fc[fc] and fc not in unmapped]
    need(not missing, f"failure classes {missing} are named by no class row and explained by no unmapped entry")
    twice = [fc for fc in unmapped if rows_by_fc[fc]]
    need(not twice, f"failure classes {twice} are named by a class row and listed unmapped")
    unheld = [fc for fc, names in rows_by_fc.items()
              if names and all(set(classes[name]["excluded"]) == set(KINDS) for name in names)]
    need(not unheld, f"failure classes {unheld} are named only by rows that exclude every kind, so no row can hold "
         "their evidence")
    rows = {}
    for name, c in classes.items():
        rows[name] = {"failure_class": c["failure_class"], "requirement": c["requirement"],
                      "delegated": c["delegated"],
                      "open": [k for k in KINDS if k not in c["evidence"] and k not in c["excluded"]],
                      "excluded": [k for k in KINDS if k in c["excluded"]]}
        if c["delegated"] == DELEGATE:
            rows[name]["unrun"] = [k for k in mf.EVIDENCE if k in acceptance_classes[name]["unrun"]]
    return {"failure_classes": rows_by_fc, "unmapped": dict(unmapped), "classes": rows}


def distinct_texts(value):
    """Whether `value` is a non-empty list of distinct strings, each holding a character other than whitespace."""
    return isinstance(value, list) and bool(value) and all(map(filled, value)) and len(set(value)) == len(value)


def item_source(item, record, ctx, runbook_ids):
    """Refuse an item whose source is outside the grammar or names evidence of another kind than the item's."""
    name, kind, source = item["id"], item["kind"], item["source"]
    need(source is None or filled(source), f"item {name} source is neither null nor a text")
    need(kind != "review" or source is None or source == "review" or source.startswith("gate:"),
         f"item {name} is a review item whose source {source!r} is a machine receipt")
    if source is None or source == "review":
        need(source is None or kind == "review", f"item {name} cites a reviewer but is of kind {kind}")
        return
    head, _, rest = source.partition(":")
    cls, floor = item["class"], item["floor"]
    delegated = record["classes"].get(cls, {}).get("delegated") == DELEGATE
    need(not delegated or floor not in ("safety", "retention") or kind not in mf.EVIDENCE
         or source == f"{DELEGATE}:{cls}/{floor}", f"item {name} is a {floor} floor item of acceptance class {cls}, so "
         f"it cites {DELEGATE}:{cls}/{floor} or is an open gap, and cites {source}")
    if head == "gate":
        # Named first: the binding rule below also refuses an unknown gate.
        need(rest in GATES, f"item {name} cites gate {rest!r}, which is no gate")
        need(name == rest and floor == "activation" and ACTIVATION.get(rest) == kind, f"item {name} cites {source}: a "
             "gate source belongs to the activation floor item named for that gate, of the kind ACTIVATION gives it")
    elif head == DELEGATE:
        cited, _, column = rest.partition("/")
        need(cls == cited and delegated and column in acc.COLUMNS and kind in mf.EVIDENCE, f"item {name} cites "
             f"{source}: an acceptance item reads one acceptance kind cell of its own delegated class")
        need(column != "retention" or not ctx["acceptance"]["classes"][cls]["cold"], f"item {name} cites the "
             f"retention of {cls}, which starts cold and claims no retention")
        need(column in ctx["acceptance"]["classes"][cls]["evidence"].get(kind, {}), f"item {name} cites {source} "
             f"under {kind}, a cell the acceptance record cites nothing in")
    elif head == "record":
        entry = ctx["catalog"].get(rest)
        need(entry is not None, f"item {name} cites catalog record {rest!r}, which the catalog lacks")
        need(JOB_KINDS.get(entry["job"]) == kind, f"item {name} cites record {rest} of job {entry['job']}, which is "
             f"no {kind} evidence")
        need(rest not in ctx["acceptance_cited"][1], f"item {name} cites {rest}, whose receipt has two homes: the "
             "acceptance record cites it")
    elif head == "runbook":
        need(kind == "rehearsal" and rest in runbook_ids, f"item {name} cites {source}: a runbook item is a "
             "rehearsal of an index entry")
    elif head == GAMEDAY:
        found = gameday_kind(rest, ctx)
        need(found is not None, f"item {name} cites {source}, which names no package of the game-day catalog")
        need(found == kind, f"item {name} cites {source}: a game-day item is of the evidence kind its package's mode "
             "produces, a tabletop rehearsal and a staging run staging")
    elif source == "hit-gate" or head == "fis":
        need(kind == "hardware" and (head != "fis" or rest in ctx["fis"]["profiles"]), f"item {name} cites "
             f"{source}: a hit-gate or fault-injection item is hardware evidence of a named profile")
    else:
        need(False, f"item {name} cites {source!r}, which names no source this record grades")


def applicable(value):
    """Whether `value` is `applicable` or {not_applicable, approver}: a reason and a null or named approver."""
    return value == "applicable" or isinstance(value, dict) and set(value) == {"not_applicable", "approver"} and filled(
        value["not_applicable"]) and (value["approver"] is None or filled(value["approver"]))


def check_item(i, record, ctx, runbook_ids):
    """Refuse one item off its shape, its class row or its source grammar."""
    name, cls, kind = i["id"], i["class"], i["kind"]
    need(filled(i["criterion"]), f"item {name} has no criterion")
    need(i["domain"] in DOMAINS, f"item {name} domain {i['domain']!r} is none of {list(DOMAINS)}")
    need(cls is None or isinstance(cls, str) and cls in record["classes"], f"item {name} names no class row")
    need(isinstance(i["requirement"], str) and REQUIREMENT.fullmatch(i["requirement"]), f"item {name} names "
         "no requirement")
    row = record["classes"][cls] if cls is not None else {}
    need(not row.get("requirement") or i["requirement"] == row["requirement"], f"item {name} names "
         f"{i['requirement']}, but its class {cls} evidences {row.get('requirement')}")
    need(kind in KINDS, f"item {name} kind {kind!r} is none of {list(KINDS)}")
    need(applicable(i["applicability"]), f"item {name} applicability is neither applicable nor {{not_applicable, "
         "approver}")
    need(i["applicability"] == "applicable" or i["floor"] in (None, "retention"), f"item {name} is a {i['floor']} "
         "floor item, and only an item off the floors or on the retention floor may read not applicable")
    need(i["applicability"] != "applicable" or kind not in row.get("excluded", {}), f"item {name} is an applicable "
         f"{kind} item of class {cls}, which excludes {kind}")
    need(distinct_texts(i["invalidators"]) and set(i["invalidators"]) <= set(INVALIDATORS), f"item {name} invalidators "
         f"are no distinct list of {list(INVALIDATORS)}")
    need(i["max_age_days"] is None or gate.integer(i["max_age_days"], 1), f"item {name} max_age_days")
    need(i["floor"] is None or i["floor"] in FLOORS, f"item {name} floor {i['floor']!r} is none of {list(FLOORS)}")
    need(filled(i["gap_owner"]), f"item {name} names no gap owner")
    item_source(i, record, ctx, runbook_ids)


def check_floors(record, ctx, by_floor):
    """Refuse a floor without the items FLOORS, ACTIVATION and FLOOR_ITEMS require of it, and a class row without
    its safety item and, when warm, its retention item."""
    need(all(by_floor.values()), f"floors {[f for f, held in by_floor.items() if not held]} hold no item")
    activation = {i["id"]: i["source"] for i in by_floor["activation"]}
    need(activation == {g: f"gate:{g}" for g in ACTIVATION}, f"the activation floor is not the items of gates "
         f"{list(ACTIVATION)}")
    for floor, required in FLOOR_ITEMS.items():
        held = {i["id"]: i["kind"] for i in by_floor[floor]}
        missing = [f"{name} ({kind})" for name, kind in required.items() if held.get(name) != kind]
        need(not missing, f"the {floor} floor lacks {missing}: it holds each item FLOOR_ITEMS names at its kind")
    acceptance = ctx["acceptance"]["classes"]
    for name, c in record["classes"].items():
        cold = c["delegated"] == DELEGATE and acceptance[name]["cold"]
        retention = [i["id"] for i in by_floor["retention"] if i["class"] == name]
        need(not cold or not retention, f"class {name} starts cold and claims no retention, but holds retention "
             f"floor items {retention}")
        waived = [i["id"] for i in by_floor["retention"] if i["class"] == name and i["applicability"] != "applicable"]
        need(c["delegated"] != DELEGATE or not waived, f"class {name} is a warm acceptance class, so its retention "
             f"floor items {waived} cannot read not applicable")
        if c["delegated"] not in (None, DELEGATE) or set(c["excluded"]) == set(KINDS):
            continue
        for floor in ("safety", *(() if cold else ("retention",))):
            kinds = [i["kind"] for i in by_floor[floor] if i["class"] == name]
            need(kinds and len(set(kinds)) == len(kinds), f"class {name} holds {len(kinds)} {floor} floor items, "
                 "not at least one and at most one per kind")
        safety = [i["kind"] for i in by_floor["safety"] if i["class"] == name]
        need(c["delegated"] is not None or "simulation" in c["excluded"] or "simulation" in safety, f"class {name} "
             "holds no simulation safety floor item: a staging safety item stands beside its safety column")


def check_items(record, ctx, runbook_ids):
    """Refuse a malformed item table or floor map; return the report's item sections and the evidence-age and
    authority reasons."""
    items, floors = record["items"], record["floors"]
    need(isinstance(items, list) and items and all(isinstance(i, dict) and set(i) == ITEM_KEYS for i in items),
         f"items are no list of {sorted(ITEM_KEYS)} objects")
    ids = [i["id"] for i in items]
    need(all(map(filled, ids)) and len(set(ids)) == len(ids), "item ids are no distinct texts")
    for i in items:
        check_item(i, record, ctx, runbook_ids)
    by_domain = {d: [i["id"] for i in items if i["domain"] == d] for d in DOMAINS}
    empty = [d for d, held in by_domain.items() if not held]
    need(not empty, f"domains {empty} hold no item")
    need(isinstance(floors, dict) and list(floors) == list(FLOORS) and all(map(filled, floors.values())),
         f"floors are not {list(FLOORS)} with a meaning each")
    by_floor = {f: [i for i in items if i["floor"] == f] for f in FLOORS}
    check_floors(record, ctx, by_floor)
    waived = {i["id"]: dict(i["applicability"]) for i in items if i["applicability"] != "applicable"}
    report = {"domains": by_domain, "floors": {f: [i["id"] for i in held] for f, held in by_floor.items()},
              "not_applicable": waived,
              "gaps": {i["id"]: i["gap_owner"] for i in items if i["source"] is None and i["id"] not in waived}}
    reasons = {"evidence-age": [f"POLICY UNDEFINED: item {i['id']} has a null max_age_days" for i in items
                                if i["max_age_days"] is None],
               "authority": [f"item {name} reads not applicable with no approver: {w['not_applicable']}"
                             for name, w in waived.items() if w["approver"] is None]}
    return report, reasons


def same_person(a, b):
    """Whether handles `a` and `b` read alike once case and surrounding whitespace are set aside."""
    return a.strip().casefold() == b.strip().casefold()


def check_launch(record):
    """Refuse a malformed wave plan or authority; return the authority gate's reasons."""
    waves, authority = record["waves"], record["authority"]
    need(isinstance(waves, dict) and set(waves) == {"unit", "order", "authorization"} and waves["unit"] == "az-color"
         and distinct_texts(waves["order"]) and waves["authorization"] == AUTHORIZATION, "waves are not one az-color "
         f"unit at a time in an order, each authorized by {AUTHORIZATION}")
    need(isinstance(authority, dict) and list(authority) == list(ROLES) and all(
        v is None or filled(v) for v in authority.values()), f"authority is not the roles {list(ROLES)}, each null or "
         "a role")
    reasons = [f"authority role {role} is null" for role, v in authority.items() if v is None]
    if None not in authority.values() and same_person(authority["launch"], authority["risk"]):
        reasons.append("authority roles launch and risk name one role, and the launch authority is never the only "
                       "accepter of the residual risk")
    return {"authority": reasons}


def runbook_slug(value):
    """Whether `value` is a runbook slug, the id of a runbook index entry: a letter or digit, then letters, digits,
    `-` and `_`."""
    return isinstance(value, str) and SLUG.fullmatch(value) is not None


def check_alarms(ctx):
    """The alarm catalog's rows as id -> row, or None when it is absent; refuse a malformed catalog."""
    data = ctx["files"]["alarms_sha256"]
    if data is None:
        return None
    catalog = parse(data, "alarm catalog")
    rows = catalog.get("rows") if isinstance(catalog, dict) else None
    if not isinstance(rows, list) or not all(
            isinstance(r, dict) and filled(r.get("id")) and r.get("severity") in SEVERITIES
            and runbook_slug(r.get("runbook")) for r in rows):
        raise Refusal("malformed alarm catalog: it holds no rows list of {id, severity page or ticket, runbook "
                      "slug}")
    ids = [r["id"] for r in rows]
    need(len(set(ids)) == len(ids), "an alarm id repeats", "alarm catalog")
    need(all(r.get("basis") is None or isinstance(r["basis"], dict) and all(map(filled, r["basis"].values()))
             for r in rows), "a row's basis is neither null nor an object of labels", "alarm catalog")
    return {r["id"]: r for r in rows}


def anchors(content):
    """The anchors a Markdown file defines as GitHub renders them, read line by line over a subset of Markdown, from the
    lines outside fenced blocks and HTML comment blocks. A fence opens, behind at most three spaces, on a run of three
    or more backticks (whose remainder holds no backtick) or tildes and closes on such a run of its opening character at
    least as long, followed by spaces and tabs alone; a comment block opens on a line led by `<!--` with no `-->` after
    its `<!` and closes on the line holding `-->`. Lines end at LF, CR or CRLF. A visible line contributes the id or
    name of an `<a id="...">` or `<a name="...">` whose whole open tag leads the line (LEADING): at most three spaces
    and the quote and list markers the line begins with (`>` with one space, a bullet or an ordered marker with its one
    space, each after at most three spaces), then `<a`, the quoted id or name, any further attributes and `>` or `/>`,
    with spaces, tabs or form feeds between them. Nothing earlier on the line can then own the tag, and no line of an
    indented code block matches: such a line is indented four columns past the markers on it, or four columns past the
    content of a list item an earlier line opened. An id or name holding `&` counts nothing, since the page decodes it
    to another id. A visible line also contributes an ATX heading's slug, read from the heading's source text. A slug
    keeps a link's text and drops its destination, which may hold one level of balanced parentheses; it drops a closing
    run of `#` that follows whitespace, is lowercased, loses every character other than a letter, a digit, `-`, `_` and
    a space, and reads each space as `-`. A repeated slug takes the suffix `-N`, N raised until the result differs from
    every earlier heading anchor.

    The scan reads each line alone. Of the page's structure it models the fenced and comment blocks the first paragraph
    states and nothing else: a quote, a list item, a raw HTML block, indented code and a span that runs across the lines
    of a paragraph are unseen. So it differs from the page in two directions. It hides a rendered anchor that follows
    other content on its line, a heading on a quote or list-marker line, the page's slug of a heading that holds markup
    other than a link (a tag, emphasis markers or an entity, which stay in the scan's slug), and an anchor on a line
    indented four columns inside a list item. A path naming such an anchor is refused by name, and the anchor counts
    once its tag leads a line. It counts an anchor or heading that the page shows as code or text, or hides, on a line
    an unseen construct holds. A code span, a comment, a tag or a link that opens on an earlier line of the paragraph
    and closes on a later one holds the lines between. A raw HTML block holds its lines up to the next blank line when a
    line led by a block tag such as `<details>` opens it, or a line that holds a lone complete tag and continues no
    paragraph (the file's first line, or a line after a blank line, a heading or a closed block), and up to its closing
    tag when `<pre>`, `<script>`, `<style>` or `<textarea>` opens it; the page shows an ATX line inside it as text and
    opens no fence on a run inside it. A fenced or comment block inside a quote, or opened on a list item's marker line,
    opens nothing in the scan, which reads its lines as text. The scan's fence opens and closes only on a line that
    starts with a fence run behind at most three spaces. The page's differs in a list item and in a raw HTML block: it
    opens a fence on an item's marker line and behind four or more columns (a tab included) on the item's later lines,
    closes an item's fence on a run behind that many columns and where the item ends, and opens none on a run inside a
    raw HTML block. Where the two differ, the scan's fence state leaves the page's until a later run brings them
    together: the scan reads lines the page fences as text, so an anchor or heading on one counts when the line is
    indented under four columns, and it can read the fenced blocks that follow as text and the text between them as
    fenced."""
    return {anchor for _, anchor, _ in marks(content)}


def blocked(content):
    """Each line of `content` as (line number, line, block): the block is None for a line outside the fenced blocks
    and the HTML comment blocks `anchors` states, `fence` for a line of a fenced block and `comment` for a line of
    a comment block, the lines that open and close a block among them. Lines are numbered from 0 as LINE_END splits
    them."""
    fence, comment = None, False
    for number, line in enumerate(LINE_END.split(content)):
        if comment:
            comment = "-->" not in line
            yield number, line, "comment"
            continue
        marker = FENCE.match(line)
        if fence is not None:
            if marker and marker.group(1)[0] == fence[0] and len(marker.group(1)) >= len(fence) and not marker.group(
                    2).strip(" \t"):
                fence = None
            yield number, line, "fence"
            continue
        if marker and not (marker.group(1)[0] == "`" and "`" in marker.group(2)):
            fence = marker.group(1)
            yield number, line, "fence"
            continue
        opener = COMMENT.match(line)
        if opener and "-->" not in line[opener.end() - 2:]:
            comment = True
            yield number, line, "comment"
            continue
        yield number, line, None


def visible(content):
    """The lines of `content` outside the fenced blocks and the HTML comment blocks `anchors` states (`blocked`),
    each as (line number, line), the lines that open and close a block left out."""
    return ((number, line) for number, line, block in blocked(content) if block is None)


def unspanned(shown):
    """Each line of `shown`, pairs of (line number, line) in line order, without its code spans, by its number, and
    None for a line whose code spans the scan cannot tell. The scan pairs backticks on one line (SPAN): a run of
    them opens a span that the next run of that length on the line closes, and a run behind a backslash opens none.
    The page pairs a run with the next run of its length in the paragraph, on a later line too, and opens a span
    behind a backslash that another backslash escapes. So a line that keeps a backtick outside the spans SPAN
    pairs on it is not read: the page can close a span from that backtick on a later line, or pair it with another
    backtick of its own line, and then shows as text what SPAN took for code. The page also pairs no backtick
    inside markup it has begun to read: a tag, the destination, title or label of a link, a web address, which
    runs from `://` or `www.` to the next blank, and the label of a footnote's definition, which it reads ahead of
    the line's text. SPAN opens a span at such a backtick. So a line is not read
    either where the text ahead of a span is outside the plain form BARE reads (it holds a `<` other than in a
    closed anchor that leads its line, or a link other than a whole `[text](destination)`), ends inside a web
    address (ADDRESS) or ends inside a footnote's label, behind a `[^` that no `]` follows (FOOTNOTE). That text
    runs back to the span before it, over the lines of the run between them too,
    each held to the form by itself: the page reads a link's destination, title and label on the lines after the
    one that opens the link. Text that no span follows in its run is held to no form here. Nor is a line read
    that follows an unread one in
    its run of lines, since a span that closes there moves every pair behind it. A run ends where a paragraph ends
    at the latest: at a blank line, of spaces and tabs alone, and at a line `shown` leaves out, as `visible` leaves
    out the lines of a fenced block and of a comment block. On every other line each backtick opens or closes a
    span of that line, on the page as in the scan, where the line is text of a paragraph or of a heading. The scan
    models no table and no raw HTML block (`anchors`): the page ends a table cell at a pipe inside a span, and
    pairs no backticks inside a raw HTML block, which can run on behind a blank line, so a span the scan reads on
    such a line can hold what the page shows as text."""
    rest, last, loose, plain = {}, None, False, True
    for at, line in shown:
        if last != at - 1 or not line.strip(" \t"):
            loose, plain = False, True
        last = at
        parts = SPAN.split(line) if "`" in line else [line]
        text = "".join(parts[::2])
        loose = loose or "`" in text or len(parts) > 1 and not plain or any(
            not BARE.fullmatch(ahead) or ADDRESS.search(ahead) or FOOTNOTE.search(ahead) for ahead in parts[:-1:2])
        plain = plain and bool(BARE.fullmatch(parts[-1]))
        rest[at] = None if loose else text
    return rest


def marks(content):
    """The anchors `anchors` reads from `content`, in line order, each as (line number, anchor, level): the ATX level of
    a heading's slug, and 0 for an explicit anchor, over the lines `visible` gives."""
    seen = {}
    for number, line in visible(content):
        lead = LEADING.match(line)
        if lead:
            yield number, lead.group(1), 0
        heading = HEADING.match(line)
        if not heading:
            continue
        words = line[heading.end():].strip()
        closed = words.rstrip("#")
        if closed != words and (not closed or closed[-1] in " \t"):
            words = closed.strip()
        title = LINK.sub(r"\1", words).lower()
        base = anchor = re.sub(r"[^\w\- ]", "", title).replace(" ", "-")
        while anchor in seen:
            seen[base] += 1
            anchor = f"{base}-{seen[base]}"
        seen[anchor] = 0
        yield number, anchor, heading.group(0).count("#")


def cited_anchors(content):
    """The README anchors the runbook text `content` links, "" standing for the whole README. A link is an inline
    link or a reference definition whose destination names README.md within its first 300 characters, none of them
    a bracket or a parenthesis. The scan reads a link by this shape wherever it stands, so link-shaped text that the
    page shows as code or as plain text cites what its destination names, and the digest then covers more than the
    page links. Each mention of README.md is counted by itself, so such text leaves a link in another form beside
    it citing the whole README. The destination `README.md#anchor`, alone or with a leading `./`, angle brackets or
    a title, cites that anchor: one that holds no blank, parenthesis, angle bracket or backslash (TARGET) and that
    its own form of destination ends, `>` in angle brackets and a blank, a closing parenthesis or the text's end
    in a bare one. An anchor that `decoded` reads another way, as one written with a percent escape or a
    character reference, cites the anchor it decodes to and the whole README. Every other
    destination naming README.md (one with no anchor, in another directory, in a URL, with an anchor over 300
    characters, with an anchor that holds one of those characters or that the other form's closer follows) cites
    the whole README, and so does every
    other place `content` holds the name README.md (a reference definition whose destination stands on the line
    after its label, a mention in a sentence) or holds it spelled with such an escape (`decoded`), so an edit
    anywhere in the README stales the entry. Such a place also cites the fragment written after the name, directly
    or behind a query (FRAGMENT, in `content` and in its `decoded` form), so that `cited_sections` looks it up: a
    dead anchor is reported in whatever place it is written. The fragment is read to where the page ends it:
    behind a name that stands directly after `<`, with no blank between, to `>` or the line's end, so a
    parenthesis and a blank are characters of it; behind any other, to the next blank or to the closing
    parenthesis of an inline link around it (`enclosed`), so `>` is; and a backslash keeps the `>` or the
    parenthesis behind it in the fragment (ESCAPED). So one that goes on behind `>`, a parenthesis, a bracket or
    a quote, or behind a blank inside angle brackets, is looked up whole and resolves to no anchor. The bounds
    keep the scan linear in the size of `content`."""
    whole = decoded(content)
    named = max(content.count("README.md"), whole.count("README.md"))
    if not named:
        return set()
    links = [found.groups()[:3] if found.group(1) else found.groups()[3:] for found in CITES.finditer(content)]
    here = [anchor for file, anchor, ended in links if CITED.fullmatch(file) and ended is not None and anchor]
    cited = {decoded(anchor) for anchor in here} | {"" for anchor in here if decoded(anchor) != anchor}
    if named > len(links) or len(here) < len(links):
        cited |= {"", *(decoded(anchor) for text in (content, whole) for angled, held, bare in FRAGMENT.findall(text)
                        for anchor in [held if angled else enclosed(bare)] if anchor)}
    return cited


def enclosed(fragment):
    """`fragment`, a run of text after `#`, up to the first closing parenthesis that no parenthesis of the run
    opens: the one that ends an inline link around it. A fragment with balanced parentheses is kept whole, and a
    parenthesis behind a backslash that escapes it (ESCAPED) neither opens nor closes."""
    depth = 0
    for mark in ENCLOSING.finditer(fragment):
        if mark.group() == "(":
            depth += 1
        elif mark.group() == ")" and not depth:
            return fragment[:mark.start()]
        elif mark.group() == ")":
            depth -= 1
    return fragment


def cited_sections(cited, readme):
    """The sections of README, read as the text `readme` (None when it is absent), that the anchors `cited` name
    (`cited_anchors`), as the bytes each holds, in the README's order, and the anchors of `cited` that the README
    holds no longer. The anchor "" cites the whole README; each other anchor cites the section `section_spans`
    gives it. An anchor of `cited` that the README does not hold is reported beside a whole citation too, so a link
    to it reads STALE under any digest. So is an anchor of other characters than letters, digits, `-` and `_`
    (WORD), whatever the README holds: the scan ends a link's fragment at a parenthesis, so it may have read such
    a fragment short. In a README outside the form `sectioned` reads, the scan's anchors are not the page's, so
    every anchor of `cited` is reported: none resolves there."""
    if not cited or readme is None:
        return [], sorted(cited)
    if cited != {""} and not sectioned(readme):
        return [readme.encode()], sorted(cited - {""})
    spans, parts, ends = section_spans(readme)
    missing = sorted(anchor for anchor in cited - {""} if anchor not in spans or not WORD.fullmatch(anchor))
    if "" in cited:
        return [readme.encode()], missing
    sections = ["".join(map(str.__add__, parts[start:end], ends[start:end])).encode()
                for start, end in sorted(spans[anchor] for anchor in cited if anchor in spans)]
    return sections, missing


@functools.lru_cache(maxsize=1)
def sectioned(readme):
    """Whether the README text `readme` holds only blocks, headings and anchors that `marks` reads as the page does,
    so that a linked anchor names the same heading in both and a section ends where the page ends it. Outside this
    form no link to an anchor of the README resolves (`cited_sections`). The form, over the lines outside the
    comment and fenced blocks the scan
    knows (`visible`) unless stated for every line:

    - Blocks. Every comment opener `<!--` of the README and every run of three backticks or tildes stands at the
      first column of a line, as the comment and the fence of a list item do not: the page ends those where the
      item ends, and the scan at their closing line. Under another block the page can show a line `### ...` as
      text or code where the scan counts a heading, or show a heading the scan hides.
    - Raw HTML. Outside the code spans the scan pairs on its line (`unspanned`), a line holds `<` only in one closed
      anchor `<a id="..."></a>` or `<a name="..."></a>` that leads it, behind the quote and list markers LEADING
      reads and with no other attribute, so that the scan records the one anchor the page has there (ANCHORED),
      or in one comment that leads it (TAGGED). Any other tag can open a raw HTML block, which hides headings,
      or carry an `id`, a `name` or a heading of its own, which the page can reach by a linked anchor. The page
      ends a comment block with the whole line that holds its `-->` and shows what stands behind it as raw HTML,
      so that line, which the scan leaves out, holds no `<` behind its `-->`. A line whose code spans the scan
      cannot tell holds no `<` at all: the page can show as text a tag the scan reads between two backticks, and
      as code the anchor that leads a line.
    - Headings. A heading the scan counts holds ASCII letters, digits, single spaces between them and the marks
      `.,;()/'"?#-`, with a colon only before a space or the line's end (WORDED): the page forms its anchor from
      the text it shows, and reads markup, a short code such as `:dart:`, a run of spaces and the lower case of
      other letters its own way. No other
      line is a heading on the page: none begins with a heading's `#` run behind a quote marker, a list marker or
      four columns (LIFTED), and no line of `=` or of `-`, behind quote markers or spaces, stands under a line of
      text or opens the file (UNDERLINE). The page gives each such heading an anchor the scan does not count, which
      moves a repeated anchor to another heading.

    The cache holds the result for one README text, which every entry of one check cites."""
    lines = LINE_END.split(readme)
    if readme.count("<!--") != sum(line.startswith("<!--") for line in lines) or any(map(INSET.search, lines)):
        return False
    rest = unspanned(visible(readme))
    for at, line, block in blocked(readme):
        if block == "comment" and "<" in line.partition("-->")[2]:
            return False
        if block:
            continue
        if (not (WORDED.fullmatch(line) if HEADING.match(line) else not LIFTED.match(line))
                or "<" in line and not (rest[at] is not None and TAGGED.fullmatch(rest[at]))
                or UNDERLINE.fullmatch(line) and (not at or lines[at - 1].strip(" \t>"))):
            return False
    return True


@functools.lru_cache(maxsize=1)
def section_spans(readme):
    """The section of each anchor of the README text `readme` (`marks`) as its first line and the line after its
    last, with the lines of `readme` and the ending of each line. A heading's section runs from its line to the line
    before the next heading of its level or above. An explicit anchor's section runs to the line before the next
    heading; when only blank lines and other explicit anchors stand between the anchor and that heading, the anchor
    labels the heading, and its section runs through the heading's. An anchor behind the quote and list markers
    LEADING reads labels the heading as one at the head of its line does. An anchor that repeats names its first
    section.
    The cache holds the result for one README text, which every entry of one check cites."""
    parts = LINE_END.split(readme)
    found = list(marks(readme))
    headings = [(line, level) for line, _, level in found if level]
    starts = [line for line, _ in headings]
    closes, pending = [len(parts)] * len(headings), []
    for at, (line, level) in enumerate(headings):
        while pending and headings[pending[-1]][1] >= level:
            closes[pending.pop()] = line
        pending.append(at)
    labels = []
    for at, line in enumerate(starts):
        first, floor = line, starts[at - 1] if at else -1
        while first - 1 > floor and ANCHORS_ONLY.fullmatch(parts[first - 1]):
            first -= 1
        labels.append(first)
    spans = {}
    for line, anchor, level in found:
        at = bisect.bisect_left(starts, line)
        if level or at < len(starts) and labels[at] <= line:
            spans.setdefault(anchor, (line, closes[at]))
        else:
            spans.setdefault(anchor, (line, starts[at] if at < len(starts) else len(parts)))
    return spans, parts, LINE_END.findall(readme) + [""]


def rested_digest(data, sections, sources=()):
    """The digest a rehearsal records for a runbook with the bytes `data`, the README sections `sections` it links
    (`cited_sections`) and the production sources `sources` those sections cite (`bound_sources`): the SHA-256 of
    `data` when it links no section, and otherwise the SHA-256 of the 32-byte SHA-256 digests of `data` and of each
    section, in that order. Each part is bound by its own digest, so bytes moved from the end of one part to the
    start of the next change the result. When the sections cite sources, the result is the SHA-256 of that 32-byte
    digest followed, for each source in path order, by its path, the section anchor and the symbol of each
    declaration the sections list anchors in it for a cited line the entry links, each behind a NUL byte, a NUL byte
    and the 32-byte SHA-256 of its file. The entry so records those files, and the declaration each linked section
    names in them, as its own rehearsal met them."""
    if not sections:
        return hashlib.sha256(data).hexdigest()
    rested = hashlib.sha256(b"".join(hashlib.sha256(part).digest() for part in (data, *sections)))
    if not sources:
        return rested.hexdigest()
    return hashlib.sha256(rested.digest() + b"".join(
        b"\0".join(part.encode() for part in (path, *(part for pair in pairs for part in pair))) + b"\0"
        + bytes.fromhex(digest) for path, pairs, digest in sources)).hexdigest()


def dated(value):
    """Whether `value` is a calendar date written YYYY-MM-DD."""
    try:
        return isinstance(value, str) and DATE.fullmatch(value) is not None and bool(datetime.date.fromisoformat(value))
    except ValueError:
        return False


def need_index(condition, message):
    need(condition, message, "runbook index")


def runbook_file(name, path, root):
    """The bytes and text of runbook `path`, a regular file that `open_beneath` reaches from `root` in the spelling
    `path`, under docs/runbooks/failover/, of at most INPUT_LIMIT bytes; refuse any other spelling, a link at any
    component of the path and a file that does not decode as UTF-8."""
    need_index(path.startswith(RUNBOOKS), f"runbook {name} names {path}, which is no file under {RUNBOOKS}")
    try:
        opened = open_beneath(root, path)
    except FileNotFoundError:
        opened = None
    if opened is None:
        raise Refusal(f"malformed runbook index: runbook {name} names {path}, which is no file under {RUNBOOKS} in its "
                      "own spelling")
    data = gate.read_open(*opened, f"runbook {name}", INPUT_LIMIT)
    try:
        return data, data.decode()
    except UnicodeDecodeError as error:
        raise Refusal(f"malformed runbook index: runbook {name} names {path}, which is no UTF-8 text: "
                      f"{error}") from error


def source_text(path, data):
    """Whether `data`, the bytes of source `path`, decodes as its language reads it: Rust as UTF-8, Python in the
    encoding its PEP 263 line or byte-order mark declares (UTF-8 by default)."""
    try:
        encoding = tokenize.detect_encoding(io.BytesIO(data).readline)[0] if path.endswith(".py") else "utf-8"
        data.decode(encoding)
    except (SyntaxError, LookupError, UnicodeDecodeError):
        return False
    return True


def anchored_source(owner, kind, path, symbol, seen):
    """The bytes of the source at `path`, in which the anchor `symbol` resolves as production code, for the anchor
    of kind `kind` (`action` or `source`) that `owner` holds. Refuse a path in another spelling than its source's
    repository-relative path, a source of more than INPUT_LIMIT bytes, an anchor that does not resolve as production
    code and a source that does not decode as its language reads it. The source is read once, through
    `open_beneath`, whenever its path resolves, and the anchor and the decoding judge those bytes, at the place the
    path resolved to before the read: `mf.resolve` takes that file and resolves the path no second time. A path
    that resolves to anything but a regular file is refused, and for a path that does not resolve the anchor is
    judged in no bytes, so `mf.resolve` opens no source here. The size is judged before the source is read or
    parsed. The parent modules `mf.resolve` reads to place the file in a build are other files, read on their own,
    and no digest binds them. `seen` holds what this check has read and resolved: by path, the one read of a
    source, in which every anchor of that file is judged, and by path and symbol, each anchor resolved, so an
    anchor that several entries or sections hold is resolved once."""
    key = (path, symbol) if isinstance(path, str) and isinstance(symbol, str) else None
    if key in seen:
        return seen[key]
    if key and path in seen:
        target, data = seen[path]
    else:
        target = mf.repository_path(path)[1] if filled(path) else None
        need_index(target is None or target.relative_to(mf.ROOT).as_posix() == path, f"{owner} {kind} {path} is "
                   "not its source's repository-relative path")
        data = b""
        if target is not None:
            try:
                opened = open_beneath(mf.ROOT, path)
            except FileNotFoundError:
                opened = None
            if opened is None:
                raise Refusal(f"malformed runbook index: {owner} {kind} source {path} is no file in its own "
                              "spelling")
            data = gate.read_open(*opened, f"{owner} {kind} source", INPUT_LIMIT)
        if key:
            seen[path] = target, data
    why = mf.resolve({"path": path, "symbol": symbol}, producer=True, content=data, target=target)
    need_index(why is None, f"{owner} is STALE: its {kind} anchor {path} {symbol!r} does not resolve as "
               f"production code: {why}")
    need_index(source_text(path, data), f"{owner} is STALE: its {kind} source {path} does not decode as its "
               "language reads it")
    if key:
        seen[key] = data
    return data


def check_action(name, action, verified, seen):
    """Refuse an action anchor whose digest is malformed or that `anchored_source` refuses (with the anchors `seen`
    of this check), a verified entry's action without a digest and a DRAFT entry's action with one; return why the
    entry reads STALE (the source changed after its sha256 was recorded), or None. The digest judges the bytes the
    anchor was resolved in."""
    path, symbol, digest = action["path"], action["symbol"], action["sha256"]
    need_index(digest is None or mf.digest(digest), f"runbook {name} action {path} {symbol!r} sha256 is neither null "
               "nor a SHA-256")
    data = anchored_source(f"runbook {name}", "action", path, symbol, seen)
    need_index(verified == (digest is not None), f"runbook {name} is "
               f"{'verified without' if verified else 'DRAFT with'} the sha256 of its action source {path}")
    if digest is not None and hashlib.sha256(data).hexdigest() != digest:
        return f"runbook {name} is STALE: its action source {path} changed after its sha256 was recorded"
    return None


def check_rehearsal(name, e, defined):
    """Refuse a malformed rehearsal, one its author executed, and a status other than DRAFT without the rehearsal,
    rung, paths, digest and revision it needs; `defined` holds the file's anchors, which `paths` names."""
    status, r = e["status"], e["rehearsal"]
    need_index(r is None or isinstance(r, dict) and set(r) == REHEARSAL_KEYS, f"runbook {name} rehearsal is neither "
               f"null nor {sorted(REHEARSAL_KEYS)}")
    if r is not None:
        need_index(mf.digest(r["record_sha256"]), f"runbook {name} rehearsal record_sha256 is no SHA-256")
        need_index(filled(r["executor"]) and filled(r["author"]), f"runbook {name} rehearsal names no executor and "
                   "author handle")
        need_index(dated(r["date"]), f"runbook {name} rehearsal date is no YYYY-MM-DD calendar date")
        need_index(r["result"] in RESULTS, f"runbook {name} rehearsal result is none of {list(RESULTS)}")
        need_index(not same_person(r["executor"], r["author"]), f"runbook {name} was rehearsed by its author: a "
                   "rehearsal counts only when someone other than the author executes it")
    unknown = sorted(set(e["paths"]) - defined)
    need_index(not unknown, f"runbook {name} paths {unknown} are no anchors of {e['file']}")
    if status == "DRAFT":
        return
    limited = VERIFIED[status]
    need_index(r is not None and r["result"] == "MET", f"runbook {name} reads {status} without a MET rehearsal")
    need_index(bool(e["limitations"]) == limited, f"runbook {name} reads {status} "
               f"{'without' if limited else 'with'} limitations")
    need_index("tabletop" in e["rungs"], f"runbook {name} reads {status} without the tabletop rung")
    need_index(bool(e["paths"]), f"runbook {name} reads {status}, but its rehearsal names no path of {e['file']}")
    need_index(e["verified_sha256"] is not None and e["verified_revision"] is not None, f"runbook {name} reads "
               f"{status} without a verified digest and revision")


def check_entry(e, linked, root, readme, sources, seen):
    """Refuse a malformed runbook index entry, and one whose runbook cites a production source file by path that no
    action of the entry anchors, a Rust file the module tree does not place or, by a local link, a source file git
    does not track (`cited_sources`); return why it reads
    STALE, or None, and the text of its file. `linked` maps each runbook slug to the alarm ids whose rows name it, or is
    None while the alarm catalog is absent; `readme()` returns README's text, or None when it is absent, and is
    called only for an entry that records a digest and links the README; `sources()` returns the production
    sources the README cites (`check_sections`), of which the entry's digest covers those its linked sections cite
    (`bound_sources`), and is called for such an entry alone; `seen` holds the anchors this check has resolved
    (`anchored_source`)."""
    need_index(isinstance(e, dict) and set(e) == ENTRY_KEYS, f"an entry is not {sorted(ENTRY_KEYS)}")
    name, path = e["id"], e["file"]
    need_index(runbook_slug(name), f"runbook id {name!r} is no slug")
    need_index(filled(path), f"runbook {name} names no file")
    data, content = runbook_file(name, path, root)
    defined = anchors(content)
    need_index(e["kind"] in ("procedure", "investigation"), f"runbook {name} kind is neither procedure nor "
               "investigation")
    guide = GUIDE.fullmatch(Path(path).name) is not None
    need_index(guide == (e["kind"] == "investigation"), f"runbook {name} kind is {e['kind']}, but its file {path} "
               f"is {'a' if guide else 'no'} route guide: a file `RB-route-<route>.md` is an investigation guide "
               "and every other runbook a procedure")
    need_index(e["status"] in STATUSES, f"runbook {name} status is none of {list(STATUSES)}")
    actions = e["actions"]
    need_index(isinstance(actions, list) and all(isinstance(a, dict) and set(a) == ACTION_KEYS for a in actions),
               f"runbook {name} actions are no {sorted(ACTION_KEYS)} list")
    stale = [why for why in (check_action(name, a, e["status"] != "DRAFT", seen) for a in actions) if why]
    loose, shared, unread, unplaced, broken = cited_sources(content, [a["path"] for a in actions],
                                                            posixpath.dirname(path))
    need_index(not unplaced, f"runbook {name} cites a Rust source this check cannot place in a build: "
               f"{'; '.join(unplaced)}")
    need_index(not broken, f"runbook {name} links the source files {broken}, which git does not track: a local "
               "link to a `.rs` or `.py` file names a file of the revision by its path from the runbook's directory")
    need_index(not unread, f"runbook {name} names a source file on a line this check does not read in full (line "
               f"{', '.join(map(str, unread))}): a line that names a `.rs` or `.py` file keeps to plain text")
    need_index(not shared, f"runbook {name} cites {shared}, each of which names more than one production source: "
               "a runbook cites a source by a path that names one file")
    need_index(not loose, f"runbook {name} cites the production sources {loose}, which no action of its entry "
               "anchors: a runbook anchors one declaration of each production source file it cites by path")
    need_index(isinstance(e["alarms"], list) and all(map(filled, e["alarms"])), f"runbook {name} alarms are no list "
               "of alarm ids")
    if linked is not None:
        unknown = sorted(set(e["alarms"]) - set().union(*linked.values()))
        need_index(not unknown, f"runbook {name} names unknown alarms {unknown}")
        need_index(sorted(e["alarms"]) == linked.get(name, []), f"runbook {name} names alarms "
                   f"{sorted(e['alarms'])}, but the alarm catalog rows that link it are {linked.get(name, [])}")
    need_index(e["verified_sha256"] is None or mf.digest(e["verified_sha256"]), f"runbook {name} verified_sha256 is "
               "neither null nor a SHA-256")
    need_index(e["verified_revision"] is None or isinstance(e["verified_revision"], str)
               and mf.COMMIT.fullmatch(e["verified_revision"]), f"runbook {name} verified_revision is neither null "
               "nor a commit")
    rungs = e["rungs"]
    need_index(isinstance(rungs, list) and all(isinstance(g, str) and g in RUNGS for g in rungs)
               and len(set(rungs)) == len(rungs), f"runbook {name} rungs are no distinct list of {list(RUNGS)}")
    need_index(all(isinstance(e[k], list) and all(map(filled, e[k])) for k in ("paths", "limitations")),
               f"runbook {name} paths and limitations are no lists of text")
    check_rehearsal(name, e, defined)
    if e["verified_sha256"]:
        cited = sorted(cited_anchors(content))
        sections, missing = cited_sections(set(cited), readme() if cited else None)
        if missing:
            stale.insert(0, f"runbook {name} is STALE: it links {README} sections {missing}, which "
                         f"{unresolved(readme(), 'the README no longer holds')}")
        else:
            bound = bound_sources(set(cited), readme(), sources()) if cited else []
            if rested_digest(data, sections, bound) != e["verified_sha256"]:
                rests = f"{path} or the {README} sections it links {cited}" if cited else path
                rests += f" or a source those sections cite {[source for source, _, _ in bound]}" if bound else ""
                stale.insert(0, f"runbook {name} is STALE: {rests} changed after its verified_sha256 was recorded")
    return "; ".join(stale) or None, content


def linked_source(target, folder):
    """The repository-relative path the link destination `target` of a document in the directory `folder` names, when
    it is a local path to a `.rs` or `.py` file: a destination with no scheme and no host, whose path, without its
    query and fragment and with its percent escapes decoded, ends so, resolved against the directory. The
    destination is first read as the page reads it: each character reference is decoded and each backslash ahead
    of an ASCII punctuation character dropped (SPELLED), in one pass, so that neither decoding feeds the other.
    None for every other destination. A path from the site's root (`/x.py`) and one that leaves the repository
    stay as they resolve, which is no tracked file."""
    target = SPELLED.sub(lambda found: found.group()[1] if found.group(1) else html.unescape(found.group()), target)
    try:
        parts = urllib.parse.urlsplit(target)
    except ValueError:
        return None
    path = urllib.parse.unquote(parts.path)
    if parts.scheme or parts.netloc or not path.endswith((".rs", ".py")):
        return None
    return posixpath.normpath(posixpath.join(folder, path))


def source_citations(content, anchored, folder):
    """The production source files the text `content` cites by path: each citation that names one file, as the text
    cites it, with that file's repository-relative path and the numbers, from 0, of the lines that hold it; the
    citations that name more than one production source; the numbers, from 1, of the lines that name a source file
    outside plain text; why each cited Rust file outside test code that the module tree does not place is refused
    (`production`); and the local links to a source file that name no file git tracks, the four lists sorted. A
    citation is a run of letters, digits and `_.-` in two or more components that ends in `.rs` or `.py` (SOURCE),
    behind any `./` and `../` and before dots alone up to a character no path holds, so a longer file name
    (`x.py.bak`) is another file: the repository-relative path of a file, or the tail of one under `crates/` or
    `scripts/`, as `failover/restart.rs` is of `crates/kestrike/src/failover/restart.rs`. A tail that several
    production sources end in names no one of them. A citation that names only test code (`production`), a file of
    another kind or no file is left out, and so is a file name with no directory. A file among the paths `anchored`
    counts as production code, which the anchor's own check establishes.

    A link is read apart from the text. The destination of an inline link or of a link definition (LOCAL), the
    definition in one form (DEFINED: its label opens the line behind any quote and list markers and at most one
    ordinal and holds no `]`) and its destination every character up to the
    first blank, that stands outside a code span in a line of plain text, and that `linked_source` resolves against
    `folder`, the directory of the document, cites the one file at that path: a tracked file is a citation by its path
    from the root, and any other path is listed as a link that names no file, which its caller refuses. Such a
    destination is taken out of the line before the text is read, so no tail of it names a file; a destination with a
    scheme or a host stays text, and a URL so cites the file its path ends in. A line that names a source file and
    holds `]:` outside a code span, where no definition of that form opens the line, is outside plain text: the page
    can end a label there that opens on the line above, holds an escaped bracket or stands behind a marker after an
    ordinal, and the text behind it is then a destination. A destination stands on the line that opens its link: a
    line that names a source file behind a line ending in `](` or `]:` (OPENED), whatever stands ahead of the
    bracket, is outside plain text.

    Only a line that names a source file is read: one that holds `.rs` or `.py` as written or `decoded`, with any
    marks, link brackets and destinations or tags between the dot and the letters (`named`), which the page does not
    show. A tab and a form feed (BLANKS), as written or as a character reference, which the page shows as white
    space, are read as a blank where the line is `decoded`, so each ends a name. A line is also one that names a
    source file when it holds the name with a tab, a form feed or a line feed inside it, as written or as a
    character reference: a link's destination resolves without a tab and a line feed (`linked_source`), so the
    line is read a third way, `decoded` with those characters dropped. Outside a fenced block (`visible`)
    such a line keeps to plain text, as `plainly` states it for a whole
    runbook (ASCII, BARE over its text without the code spans the scan pairs, and no line whose spans the scan
    cannot tell: `unspanned`), so that the page shows no path the line spells another
    way; the line is then read as written, as `decoded`, and without the brackets and destination of a plain link and
    the emphasis marks (LINKED), each without the closed anchor that may lead it, which shows nothing. A line of a
    fenced block is code and is read as written and as `decoded`, so a URL in a command names its file under an
    escape too. No line counts as fenced in a text that holds a fence run off the
    first column, a comment, a tag outside a code span other than a closed anchor that leads its line, or a `<` on
    a line whose code spans the scan cannot tell: `visible`
    leaves out the lines of a comment block with the fenced ones, the page shows what follows a comment's end on its
    line, and it opens no fence inside a raw HTML block. In such a text a line that a fence run leads (RUN: a run
    of three or more backticks with no backtick behind it, or of tildes, behind at most three spaces) ends a run of
    lines for `unspanned` as a fenced block does and is read as written: the page reads it as a fence, as a line
    of a fenced block or as raw HTML, and pairs none of its backticks with one of another line. In such a text a
    comment or a tag that runs over a line end
    (a tag read both to its first `>` and with its quoted values whole) carries its line on: it is taken out with
    every comment and tag behind it up to the end of that logical line (`continued`, with each of the two readings
    of a tag tried first), the text between them is kept, and the text on both sides of it, where both hold any, is
    read as one line. Where that line names a
    source file, the line the comment or tag opens on is outside plain text. The source tree is listed once in a
    process, and the module tree is read only for a tail several files end in and for a citation no anchor names. A
    Refusal when the source tree cannot be listed."""
    lines = LINE_END.split(content)
    fenced = ("```" in content or "~~~" in content) and "<!--" not in content and not any(map(INSET.search, lines))
    shown = list(visible(content)) if fenced else ()
    rest = unspanned(shown)
    fenced = fenced and all(rest[at] is not None and TAGGED.fullmatch(rest[at]) for at, line in shown if "<" in line)
    outside = {at for at, _ in shown} if fenced else None
    if not fenced:
        rest = unspanned((at, line) for at, line in enumerate(lines) if not RUN.fullmatch(line))
    cites, unread, starts, links, tracked = {}, [], None, set(), source_files()
    for hidden in (*SPANNING.finditer(content), *QUOTING.finditer(content)) if (
            outside is None and "<" in content) else ():
        if "\n" in hidden.group() or "\r" in hidden.group():
            starts = starts or [0, *(end.end() for end in LINE_END.finditer(content))]
            at = bisect.bisect_right(starts, hidden.start()) - 1
            before = content[starts[at]:hidden.start()]
            if before.strip() and at + 1 not in unread and any(
                    after.strip() and (named(before + after) or named(decoded(before + after, blanks=True)))
                    for after in {continued(content, hidden.end(), readings)
                                  for readings in ((SPANNING, QUOTING), (QUOTING, SPANNING))}):
                unread.append(at + 1)
    for at, line in enumerate(lines):
        whole = line if line.isascii() and not (
            "%" in line or "&" in line or "\\" in line or UNSEEN.search(line)) else decoded(line, blanks=True)
        if at + 1 in unread or not (named(line) or whole is not line and (
                named(whole) or named(decoded(line).replace("\n", "")))):
            continue
        if outside is not None and at not in outside:
            held = [cite for text in (line, whole)[:1 + (whole is not line)] for cite in SOURCE.findall(text)]
        elif (stripped := rest.get(at, line)) is not None and line.isascii() and BARE.fullmatch(stripped) and not (
                at and (outside is None or at - 1 in outside) and OPENED.search(lines[at - 1])) and not (
                "]:" in stripped and not re.match(DEFINED, line)):
            held, spans = [], [span.span() for span in SPAN.finditer(line)]
            for link in reversed(list(LOCAL.finditer(line))):
                part = 1 if link.group(1) is not None else 2
                path = linked_source(link.group(part), folder)
                if path is None or any(first <= link.start() < last for first, last in spans):
                    continue
                line = line[:link.start(part)] + line[link.end(part):]
                if path in tracked.get(posixpath.basename(path), ()):
                    held.append(path)
                else:
                    links.add(path)
            whole = line if not ("%" in line or "&" in line or "\\" in line or UNSEEN.search(line)) else decoded(
                line, blanks=True)
            held += [cite for text in ({LED.sub("", line, 1), LED.sub("", whole, 1)} if "<" in line else {line, whole})
                     for form in (text, LINKED.sub("", text)) for cite in SOURCE.findall(form)]
        else:
            unread.append(at + 1)
            continue
        for cite in held:
            cites.setdefault(cite, set()).add(at)
    found, shared, unplaced = {}, set(), set()

    def built(path):
        try:
            return production(path)
        except Refusal as error:
            unplaced.add(str(error))
            return False

    for cite, held in cites.items():
        files = named_sources(cite)
        if len(files) > 1:
            files = [path for path in files if built(path)]
        if len(files) > 1:
            shared.add(cite)
        elif files and (files[0] in anchored or built(files[0])):
            found[cite] = (files[0], sorted(held))
    return found, sorted(shared), sorted(unread), sorted(unplaced), sorted(links)


def continued(content, start, readings):
    """The text of `content` from the offset `start` to the end of its logical line, without the comments and tags
    of that stretch: the next `<` ahead of a line end is taken out with what the first of the patterns `readings`
    to match there reads from it, and the text ahead of it is kept. A match that holds a line end carries the line
    on behind it, so the result runs through every comment and tag that opens on the line, to the first line end
    that stands in none. The text from a `<` that no reading matches is kept as it stands."""
    kept = []
    while True:
        rest = LINE_END.search(content, start)
        stop = rest.start() if rest else len(content)
        at = content.find("<", start, stop)
        more = at >= 0 and next(filter(None, (reading.match(content, at) for reading in readings)), None)
        if not more:
            return "".join(kept) + content[start:stop]
        kept.append(content[start:at])
        start = more.end()


def named(text):
    """Whether the line `text` can show `.rs` or `.py`: it holds the dot and the two letters with nothing between them
    but what the page leaves out, which is a comment or a tag on the line (TAG, its quoted attributes read whole), the
    closing bracket of a link with a destination on the line that nests parentheses one level deep, or with its
    reference label, and any character that is no letter, digit, space or dot. A line where the tail of a link follows
    the dot before the two letters are complete counts too, whatever that tail holds: a destination nested deeper, a
    title with a parenthesis or a destination on the next line can hide the rest. The line is read as written and
    without its comments and tags, so a path inside a comment counts too."""
    return bool(EXTENSION.search(text) or "<" in text and EXTENSION.search(TAG.sub("", text)))


def named_sources(cite):
    """The source files the citation `cite` names, among those git tracks (`source_files`), by the first of three
    readings that names one: the file at that path from the repository's root, in any spelling of the path; each file
    under `crates/` or `scripts/` whose path ends in it; the file at the longest tail of the citation that is a path
    from the root, as `/opt/checkout/scripts/readiness.py` and the host and path of a URL end in one. A component
    `...` inside the citation stands for one or more components left out, in each reading. At the head of the
    citation it stands for any number of them, none included: the first and second readings of the rest are taken
    together, so `.../scripts/readiness.py` names `scripts/readiness.py` and each file under `crates/` or `scripts/`
    that ends in it, and behind it a file name alone names no file, as a file name with no directory is no
    citation. A file outside the revision is named by no citation."""
    parts = posixpath.normpath(cite).split("/")
    listed = source_files().get(parts[-1], ())

    def fits(tail, lead=""):
        shape = re.compile(lead + "/".join(".+" if part == "..." else re.escape(part) for part in tail))
        return [path for path in listed if shape.fullmatch(path)]

    led = parts[0] == "..."
    rest = parts[led:]
    if led and len(rest) == 1:
        return []
    found = fits(rest)
    if (led or not found) and len(rest) > 1:
        found = sorted({*found, *(path for path in fits(rest, "(?:.+/)") if path.startswith(("crates/", "scripts/")))})
    return found or next((tails for tails in (fits(rest[at:]) for at in range(1, len(rest) - 1)
                                              if rest[at] != "...") if tails), [])


def cited_sources(content, anchored, folder):
    """The citations of the runbook text `content`, a file of the directory `folder`, that name a production source
    none of the paths `anchored` names, sorted, with the citations that name more than one production source, the
    lines that name a source file outside plain text, the refusals for unplaced files and the local links that name
    no tracked file, as `source_citations` gives them."""
    found, shared, unread, unplaced, broken = source_citations(content, anchored, folder)
    loose = sorted(cite for cite, (path, _) in found.items() if path not in anchored)
    return loose, shared, unread, unplaced, broken


def check_sections(sections, readme, seen):
    """Refuse a malformed list of README sections, the index's member `sections`, against the README text `readme` (None
    when it is absent), and a README that cites a production source the list does not anchor. Each element names one
    anchor of the README (`section_spans`; "" for the whole README) once, and the production sources that section
    cites, each with the declaration its sentence rests on: a `{path, symbol}` anchor that `anchored_source`
    resolves as production code, with the anchors `seen` of this check. A listed source is one a line of its section
    cites, and each line of the README that cites a production source (`source_citations`) lies in a listed section
    that anchors that file, so the list holds what the README cites and nothing else. In a README outside the form
    `sectioned` reads, every listed section counts as the whole README. Return each cited production source's path
    with the SHA-256 of its file, the numbers, from 0, of the lines that cite it and each declaration the list
    anchors in it, as (section anchor, first line, line past the last, symbol), which `bound_sources` reads."""
    need_index(isinstance(sections, list) and all(
        isinstance(s, dict) and set(s) == SECTION_KEYS and isinstance(s["anchor"], str)
        and isinstance(s["sources"], list) and s["sources"]
        and all(isinstance(a, dict) and set(a) == SOURCE_KEYS for a in s["sources"])
        for s in sections), f"the sections are no list of {sorted(SECTION_KEYS)} with {sorted(SOURCE_KEYS)} sources")
    anchors = [s["anchor"] for s in sections]
    need_index(len(set(anchors)) == len(anchors), f"a section of {README} repeats in the sections list")
    if readme is None:
        need_index(not sections, f"the sections list names sections of {README}, which is absent")
        return {}
    formed = sectioned(readme)
    spans, parts, _ = section_spans(readme) if formed else ({}, LINE_END.split(readme), None)
    whole = (0, len(parts))
    unknown = sorted(anchor for anchor in anchors if anchor and formed and anchor not in spans)
    need_index(not unknown, f"the sections list names sections {unknown}, which {README} does not hold")
    digests = {}
    for s in sections:
        for a in s["sources"]:
            data = anchored_source(f"{README} section {s['anchor']!r}", "source", a["path"], a["symbol"], seen)
            digests[a["path"]] = hashlib.sha256(data).hexdigest()
    found, shared, unread, unplaced, broken = source_citations(readme, digests, posixpath.dirname(README))
    need_index(not unplaced, f"{README} cites a Rust source this check cannot place in a build: {'; '.join(unplaced)}")
    need_index(not broken, f"{README} links the source files {broken}, which git does not track: a local link "
               "to a `.rs` or `.py` file names a file of the revision by its path from the README's directory")
    need_index(not unread, f"{README} names a source file on a line this check does not read in full (line "
               f"{', '.join(map(str, unread))}): a line that names a `.rs` or `.py` file keeps to plain text")
    need_index(not shared, f"{README} cites {shared}, each of which names more than one production source: the "
               "README cites a source by a path that names one file")
    cited = {}
    for path, held in found.values():
        cited[path] = sorted({*cited.get(path, ()), *held})
    covered = {}
    for s in sections:
        first, last = spans.get(s["anchor"], whole) if s["anchor"] else whole
        for a in s["sources"]:
            need_index(any(first <= line < last for line in cited.get(a["path"], ())), f"the sections list anchors "
                       f"{a['path']} for section {s['anchor']!r} of {README}, which cites no such source")
            covered.setdefault(a["path"], []).append((first, last))
    loose = sorted(f"{path} (line {line + 1})" for path, held in cited.items() for line in held
                   if not any(first <= line < last for first, last in covered.get(path, ())))
    need_index(not loose, f"{README} cites the production sources {loose}, which the sections list of the index "
               "anchors for no section that holds the line: a change that cites a production source in the README "
               "anchors one declaration of it in that list")
    anchored = {}
    for s in sections:
        first, last = spans.get(s["anchor"], whole) if s["anchor"] else whole
        for a in s["sources"]:
            anchored.setdefault(a["path"], []).append((s["anchor"], first, last, a["symbol"]))
    return {path: (digests[path], held, anchored[path]) for path, held in cited.items()}


def bound_sources(cited, readme, sources):
    """The production sources an entry rests on through the README sections its runbook links: for the anchors
    `cited` (`cited_anchors`), the README text `readme` and the sources `check_sections` returned, each source that
    a line of a linked section cites, as (path, the declarations the sections list anchors in it for those lines,
    SHA-256 of its file), in path order. A declaration is a (section anchor, symbol) pair of the list whose section
    holds such a line, the pairs sorted, so the entry rests on what each section it reads anchors and a symbol
    moved to another section changes the result. A link to the whole README, and any link into a README outside
    the form `sectioned` reads, rests on every source the README cites, under every section that anchors it."""
    if not cited or readme is None:
        return []
    spans = section_spans(readme)[0] if "" not in cited and sectioned(readme) else None
    linked = None if spans is None else [spans[anchor] for anchor in cited if anchor in spans]
    bound = []
    for path, (digest, held, anchored) in sources.items():
        read = [line for line in held if linked is None or any(first <= line < last for first, last in linked)]
        if read:
            bound.append((path, sorted({(anchor, symbol) for anchor, first, last, symbol in anchored
                                        if any(first <= line < last for line in read)}), digest))
    return sorted(bound)


def production(path):
    """Whether the source file at repository-relative `path` is one an action can anchor as production code: its
    path places it outside test code (`mf.test_code`), and a Rust file is a module that some declaring line puts in
    a build without `test` (`mf.parent_gates`). A Refusal for a Rust file outside test code that the module tree
    does not place: such a file may be in a build by a declaration `mf.parent_gates` does not read, as a `#[path]`
    attribute with a directory or a target's `path` in a manifest."""
    return not (mf.test_code(Path(path).parts) or path.endswith(".rs") and mf.parent_gates(mf.ROOT / path))


@functools.lru_cache(maxsize=1)
def source_files():
    """Every `.rs` and `.py` file that git tracks in the repository (`mf.tracked`), as its repository-relative
    path, by file name, so that a file outside the revision changes no citation's reading. One listing serves a
    check. A Refusal when git cannot list the checkout."""
    found = {}
    for folder, names in mf.tracked(mf.ROOT).items():
        for name in names:
            if name.endswith((".rs", ".py")):
                found.setdefault(name, []).append(f"{folder}/{name}" if folder else name)
    return {name: sorted(paths) for name, paths in found.items()}


def entry_digest(path, root):
    """The digest `check` compares with the `verified_sha256` of an entry whose file is the runbook at
    repository-relative `path` under `root` (`rested_digest` over the file, the README sections it links and the
    production sources those sections cite, as the index's sections list anchors them); a rehearsal record takes
    its digest from here. A Refusal for a path `runbook_file` refuses, for a runbook that links a README anchor
    that does not resolve, which `check` would read STALE under any digest, and for an index or a sections list
    that `check` refuses: the index is read as `check` reads it (`optional_file`), so only an index that nothing
    stands at reads as empty."""
    data, content = runbook_file(path, path, root)
    cited = cited_anchors(content)
    if not cited:
        return rested_digest(data, [])
    readme = readme_text(root)
    sections, missing = cited_sections(cited, readme)
    if missing:
        raise Refusal(f"runbook {path} links {README} sections {missing}, which "
                      f"{unresolved(readme, 'the README does not hold')}")
    sources = check_sections(read_index(optional_file(root, PINS["runbooks_sha256"][0]))[1], readme, {})
    return rested_digest(data, sections, bound_sources(cited, readme, sources))


def unresolved(readme, absent):
    """Why anchors of the README text `readme` (None when it is absent) that a runbook links do not resolve: the
    words `absent` for a README in the form `sectioned` reads, which lacks them, and the form's name for a README
    outside it, where none resolves."""
    if readme is None or sectioned(readme):
        return absent
    return "resolve only while the README keeps the form its rules for changing a runbook state"


def unlived(name, status):
    """The lead of the `runbooks` reason for entry `name`, read as `status`, that the rung rule holds without a live
    rung; `runbook_grade` reads an item's runbook by it."""
    return f"runbook {name} reads {status} without the isolated-live or game-day rung"


def live_rungs(entries, texts, alarms):
    """Each index id the README's rung rule holds to the isolated-live or game-day rung, with why: an entry a paging
    row names, a procedure entry whose file the guide that row names reaches for the alarm (`routed`), an entry
    whose file states a risky effect, an entry whose file states no mild one and an entry whose header states a
    mild one over markup the check does not read in full (`stated_effect`). The check reads
    text and not the page, so each of the two readings takes the tabletop minimum only from the one plain form it
    reads in full, and a file or a line in another form is held. `texts` maps each entry's file to its text;
    `alarms` holds the catalog's rows, or is None."""
    needs = {}
    effects = {path: stated_effect(content) for path, content in texts.items()}
    for e in entries:
        if effects[e["file"]] == "risky":
            needs.setdefault(e["id"], "its IRREVERSIBLE or HIGH-BLAST-RADIUS step asks of it")
    by_id = {e["id"]: e for e in entries}
    procedures = {}
    for e in entries:
        if e["kind"] == "procedure":
            procedures.setdefault(e["file"], []).append(e["id"])
    for a, r in sorted((alarms or {}).items()):
        if r["severity"] != "page" or r["runbook"] not in by_id:
            continue
        needs.setdefault(r["runbook"], f"paging alarm {a} asks of it")
        guide = by_id[r["runbook"]]
        if guide["kind"] != "investigation":
            continue
        for file in sorted(routed(texts[guide["file"]], a, procedures)):
            for slug in procedures[file]:
                needs.setdefault(slug, f"paging alarm {a} asks of it through {guide['id']}")
    for e in entries:
        if effects[e["file"]] is None:
            needs.setdefault(e["id"], f"its header, stating no READ-ONLY or REVERSIBLE effect in the row `{EFFECT}` of "
                             "the table under its title, asks of it")
        elif effects[e["file"]] == "marked":
            needs.setdefault(e["id"], "its text, holding what this check does not read in full (an HTML tag "
                             "outside a code span, a comment opener anywhere, a run of three backticks or tildes "
                             "off the first column of a line, a link other than `[text](destination)` with a plain "
                             "destination, a `<` or such a link on a line that keeps a backtick outside its code "
                             "spans or opens one inside a link, a tag, a web address or a footnote's label, or after "
                             "such a line, up to the next blank line or fenced block, or a character outside ASCII), "
                             "asks of it")
    return needs


def stated_effect(content):
    """How runbook text `content` states its highest effect: `risky`, `mild`, `marked` or None. It is risky when the
    text, as written or `decoded`, names IRREVERSIBLE or HIGH-BLAST-RADIUS anywhere, in any letter case and with
    spaces or hyphens between the words: in the header's row, in a step's Effect field, in a sentence, shown or
    hidden. The words also join over what the page shows nothing for where a paragraph runs on to its next line:
    the line end, the quote markers `>` that open the next line, each behind spaces or tabs (QUOTED), and the
    closed anchor that may lead a line (CLOSED). A `>` inside a line is text the page shows and joins no words.
    The name also counts with plain markup between any two of its characters (UNSHOWN): an emphasis or code
    mark `*`, `_`, `~` or backtick, a bracket, and the parenthesized destination of a plain link (`plainly`). A
    runbook whose header understates a step's effect is held by the step, and a mild runbook names neither class
    in its text. It is mild only in the one form the README's header contract gives: the first line is the title
    (`# `), the second is empty, the third and fourth are `| Row | Content |` and `| --- | --- |`, the lines from
    the fifth to the next empty line are rows `| Name | ... |` with no `<`, their names are HEADER_ROWS, each once
    and in that order, and the row `Highest effect and overlays` holds one more cell that begins with READ-ONLY or
    REVERSIBLE and holds letters, digits, spaces and `,;()-` alone. The page shows such a table as the file's first
    block, each row under its own name and that cell as its own text, with no markup, escape or character
    reference to read another way. A file with such a header reads `mild` when its text is plain (`plainly`), so
    that the page shows no class RISKY does not read, and `marked` when it is not. Every other file reads None."""
    if RISKY.search(content) or RISKY.search(decoded(content)):
        return "risky"
    lines = LINE_END.split(content)
    if not (lines[0].startswith("# ") and "<" not in lines[0] and tuple(lines[1:4]) == ("", *HEADER)):
        return None
    rows = lines[4:lines.index("", 4) if "" in lines[4:] else len(lines)]
    names = [name.group(1) if name else None for name in map(HEADER_ROW.fullmatch, rows)]
    if tuple(names) != HEADER_ROWS:
        return None
    if not MILD_ROW.fullmatch(rows[HEADER_ROWS.index(EFFECT)]):
        return None
    return "mild" if plainly(content, lines) else "marked"


def plainly(content, lines):
    """Whether the runbook text `content`, whose lines are `lines`, is one under which the page shows the words the
    scan reads, so that RISKY misses no class the page shows. The text is ASCII, as written and with its character
    references decoded, so no letter of another script stands for a letter of a class and no unseen character
    sits between two. Outside fenced blocks (`visible`) and the code spans the scan pairs on one line (`unspanned`),
    a line holds `<` only in one closed anchor that leads it (ANCHORED) and a link only as `[text](destination)`,
    the destination free of whitespace, quotes, parentheses, angle brackets, backslashes, `%` and `&`
    (DESTINATION, BARE): no tag, no comment, no image, no reference link and no title. A line whose code spans
    the scan cannot tell holds no `<` and no link of another form, inside what it reads as a span either: the
    page can show that text between two spans. The text holds no comment
    opener `<!--` and no run of three backticks or tildes but at the first column of a line, so the scan's fenced
    blocks are the page's. A tag or a link of another form can hide what stands between two parts of a word, as a
    `<script>` element and a nested destination do. Only a line in which ODD finds a `<` or a link of another
    form is held to this form, and only a text that holds a fence run is read for its blocks."""
    fenced = "```" in content or "~~~" in content
    if (not content.isascii() or "&" in content and not html.unescape(content).isascii() or "<!--" in content
            or fenced and any(map(INSET.search, lines))):
        return False
    if "<" not in content and not OTHER.search(content):
        return True
    shown = list(visible(content) if fenced else enumerate(lines))
    rest = unspanned(shown)
    return all(rest[at] is not None and BARE.fullmatch(rest[at]) for at, line in shown if ODD.search(line))


def decoded(text, blanks=False):
    """`text` with its character references and percent escapes decoded and its backslashes and unseen characters
    dropped (the format and control characters of Unicode's categories Cf and Cc but the line feed, a tab among
    them), so a name or a link destination spelled with them reads as the page shows or resolves it. The decoding
    is wider than the page's, which can only add a name to what a line holds. With `blanks`, a tab and a form feed
    (BLANKS), as written or as a character reference, read as a blank, which is how the page shows them; one that a
    percent escape spells is a byte of a path and is dropped with the unseen characters."""
    text = html.unescape(text)
    text = urllib.parse.unquote(BLANKS.sub(" ", text) if blanks else text).replace("\\", "")
    if text.isascii():
        return UNSEEN.sub("", text)
    return "".join(c for c in text if c == "\n" or unicodedata.category(c) not in ("Cf", "Cc"))


def plain(text):
    """`decoded(text)` without the markup a page shows no character for: HTML comments and tags that open and
    close on one line and the emphasis and code marks `*`, `_`, `~` and the backtick, so a name that markup splits
    reads whole."""
    return MARKUP.sub("", decoded(text))


def shown(text):
    """`text` without the markup of UNSHOWN, then `decoded`: the emphasis and code marks, the brackets and the
    destination of a plain link, so a name that such a link splits reads whole."""
    return decoded(LINKED.sub("", text))


def readings(text):
    """The texts in which `routed` looks for a name: `text` as `decoded`, `plain` and `shown`."""
    return decoded(text), plain(text), shown(text)


@functools.lru_cache(maxsize=16)
def read_lines(content):
    """The lines of guide text `content`, the `readings` of each, and whether the guide is in plain text
    (`plainly`), kept for the guides of one check, which reads each guide once for every alarm that names it."""
    lines = LINE_END.split(content)
    return lines, [readings(LED.sub("", line, 1) if "<" in line else line) for line in lines], plainly(content, lines)


def routed(content, alarm, files):
    """The files of `files` that guide text `content` reaches for `alarm`. An alarm whose id is no SLUG reaches
    every file of `files`: the scan looks for the id on one line, between characters no slug holds, and would find
    no id that holds a line end or another character. A guide outside plain text (`plainly`)
    reaches every file of `files` for every alarm: under a tag, a comment, an image, a reference link, a link with
    a title or an escape, or a character outside ASCII, the page can show an alarm's id or a procedure's file name
    that no reading of the text holds, as an HTML table row spread over lines and a name split by a tag do. In a
    guide in plain text a line holds a name when one of its `readings` does: its `decoded`, its `plain` or its
    `shown` text, the last of which reads a name through a plain link that splits it. A line names the alarm when
    it holds the id as a whole slug, in any block and at any indentation, in a table row of any shape or outside
    one, and reaches every file whose name under docs/runbooks/failover/ it holds as a whole file name: behind a
    directory, before an anchor or a sentence's end (dots alone up to a character no file name holds), and inside
    no longer name. When a line that names the alarm
    holds a bracket outside a plain inline link (`[text](destination)`: text without brackets, backslash, backtick,
    `<`, `>` or `&`; destination of letters, digits and `._/#-` alone, on the line), it can reach a file it does
    not spell out, and the alarm reaches every file the guide holds anywhere. The catalog's row states the alarm's
    severity; the line's own severity cell is not read. The scan reads one line at a time: a sentence that names
    the alarm on one line and the file on the next reaches nothing."""
    lines, texts, plain_text = read_lines(content)
    if not plain_text or not SLUG.fullmatch(alarm):
        return set(files)
    named = re.compile(rf"(?<![A-Za-z0-9_-]){re.escape(alarm)}(?![A-Za-z0-9_-])")
    own = [at for at, forms in enumerate(texts) if any(map(named.search, forms))]
    if any("[" in rest or "]" in rest for rest in (INLINE.sub("", lines[at]) for at in own)):
        reach = [readings(content)]
    else:
        reach = [texts[at] for at in own]
    return {file for file in files if any(
        re.search(rf"(?<![A-Za-z0-9_.-]){re.escape(file[len(RUNBOOKS):])}(?=\.*(?:[^A-Za-z0-9_./-]|\Z))", form)
        for forms in reach for form in forms)}


def readme_text(root):
    """README's text under `root`, read through `open_beneath`, or None when it is absent."""
    try:
        opened = open_beneath(root, README)
    except FileNotFoundError:
        return None
    if opened is None:
        raise Refusal(f"malformed runbook index: {README} is no file in its own spelling")
    data = gate.read_open(*opened, "runbook README", INPUT_LIMIT)
    try:
        return data.decode()
    except UnicodeDecodeError as error:
        raise Refusal(f"malformed runbook index: {README} is no UTF-8 text: {error}") from error


def read_index(data):
    """The entries and the README sections list of the runbook index with the bytes `data`, or of an empty index
    when `data` is None; refuse an envelope other than INDEX with a sections list and an entries list."""
    index = parse(data, "runbook index") if data is not None else {**INDEX, "sections": [], "entries": []}
    need_index(isinstance(index, dict) and set(index) == {*INDEX, "sections", "entries"}
               and index["index"] == INDEX["index"] and type(index["version"]) is int
               and index["version"] == INDEX["version"] and isinstance(index["sections"], list)
               and isinstance(index["entries"], list), f"the index is not {INDEX} with a sections list and an entries "
               "list")
    return index["entries"], index["sections"]


def monitors(alarms):
    """The monitors gate's reasons from the alarm catalog's rows, or from its absence (None). A row rests on an
    assumed basis when any of its numbers carries the label `assumed`, and states no basis when it labels no number."""
    if alarms is None:
        return ["the alarm catalog is absent, so the alarm cross-check is skipped"]
    bases = {a: [label.strip().casefold() for label in (r.get("basis") or {}).values()] for a, r in alarms.items()}
    assumed = [a for a, labels in bases.items() if "assumed" in labels]
    unstated = [a for a, labels in bases.items() if not labels]
    return [*([f"alarm rows {assumed} carry basis assumed"] if assumed else []),
            *([f"alarm rows {unstated} state no basis"] if unstated else []),
            *([] if alarms else ["the alarm catalog holds no row"])]


def check_runbooks(record, ctx, alarms):
    """Refuse a malformed runbook index; return each entry's status, the alarm cross-check's state and the runbooks
    reasons. The README's sections list is checked once, for an index that holds an entry or a section, after the
    entries unless a rehearsed entry that links the README asks for it first. `alarms` holds the alarm
    catalog's rows, or is None while the catalog is absent."""
    entries, sections = read_index(ctx["files"]["runbooks_sha256"])
    linked = None
    if alarms is not None:
        linked = {}
        for a, r in alarms.items():
            linked.setdefault(r["runbook"], []).append(a)
        linked = {slug: sorted(ids) for slug, ids in linked.items()}
    readme = functools.cache(functools.partial(readme_text, ctx["root"]))
    seen = {}
    sources = functools.cache(lambda: check_sections(sections, readme(), seen))
    read = [(e, *check_entry(e, linked, ctx["root"], readme, sources, seen)) for e in entries]
    if entries or sections:
        sources()
    checked = [(e, why) for e, why, _ in read]
    needs = live_rungs(entries, {e["file"]: content for e, _, content in read}, alarms)
    statuses = {e["id"]: "STALE" if why else e["status"] for e, why in checked}
    need_index(len(statuses) == len(entries), "a runbook id repeats")
    by_file = {}
    for e in entries:
        first = by_file.setdefault(e["file"], e)
        need_index({k: first[k] for k in SHARED} == {k: e[k] for k in SHARED},
                   f"runbook entries {first['id']} and {e['id']} of {e['file']} differ in {list(SHARED)}: one file "
                   "has one list of actions, one verification and one rehearsal")
    reasons = [why for _, why in checked if why]
    reasons += [f"runbook {e['id']} is DRAFT" for e in entries if e["status"] == "DRAFT"]
    reasons += [f"runbook {e['id']} reads VERIFIED WITH LIMITATIONS, so it holds the gate until a later rehearsal "
                f"lets it read VERIFIED: {'; '.join(e['limitations'])}" for e, why in checked
                if e["status"] == "VERIFIED WITH LIMITATIONS" and not why]
    reasons += [f"{unlived(e['id'], e['status'])}, which {needs[e['id']]} before the first writable wave"
                for e, why in checked
                if e["status"] != "DRAFT" and not why and e["id"] in needs and not set(LIVE) & set(e["rungs"])]
    if not entries:
        reasons.append("the runbook index holds no entry")
    if alarms is None:
        reasons.append("the alarm catalog is absent, so no runbook slug is checked")
        cross_check = "skipped: the alarm catalog is absent"
    else:
        if record["pins"]["alarms_sha256"] is None:
            reasons.append("pin alarms_sha256 is null, so the rows these entries answer are unpinned")
        if not alarms:
            reasons.append("the alarm catalog holds no row")
        missing = [(r["severity"], f"{r['severity']} alarm {a} names runbook {r['runbook']}, which has no index entry")
                   for a, r in alarms.items() if r["runbook"] not in statuses]
        need_index(all(severity != "page" for severity, _ in missing),
                   "; ".join(why for severity, why in missing if severity == "page"))
        reasons += [why for _, why in missing]
        cross_check = f"checked: {len(alarms)} alarm rows against {len(entries)} index entries"
    return statuses, cross_check, {"runbooks": reasons}


def check_fis(ctx):
    """Refuse a fault-injection profile manifest without a profiles map and an eligible-types map; return the
    manifest."""
    fis = ctx["fis"]
    need(isinstance(fis, dict) and isinstance(fis.get("profiles"), dict) and isinstance(fis.get("eligible_types"), dict)
         and all(isinstance(row, dict) for row in fis["profiles"].values()), "it holds no profiles map of objects and "
         "no eligible_types map", "fault-injection profiles")
    return fis


def check_gameday_catalog(ctx, runbooks):
    """Refuse a malformed game-day catalog; return its entries by id, or None when its file is absent. `runbooks` holds
    the runbook index ids."""
    if ctx["files"]["gamedays_sha256"] is None:
        return None
    catalog = ctx["gamedays"]
    ok = functools.partial(need, what="game-day catalog")
    ok(isinstance(catalog, dict) and set(catalog) == {"catalog", "version", "run_rule", "budgets", "entries"}
       and catalog["catalog"] == "failover-gamedays" and gate.integer(catalog["version"], 1)
       and filled(catalog["run_rule"]), "the head is not failover-gamedays {version, run_rule, budgets, entries}")
    budgets, entries = catalog["budgets"], catalog["entries"]
    ok(isinstance(budgets, dict) and list(budgets) == list(BUDGETS) and all(
        isinstance(b, dict) and set(b) == {"unit", "meaning", "value"} and b["unit"] == BUDGETS[k]
        and filled(b["meaning"]) and (b["value"] is None or gate.positive(b["value"])) for k, b in budgets.items()),
       f"budgets are not {BUDGETS} by id and unit, each {{unit, meaning, value null or positive}}")
    ok(isinstance(entries, list) and all(isinstance(e, dict) and set(e) == GAMEDAY_KEYS for e in entries)
       and [e["id"] for e in entries] == list(GAMEDAYS), f"entries are not {list(GAMEDAYS)} of {sorted(GAMEDAY_KEYS)}")
    for e in entries:
        check_package(e, budgets, ctx["fis"], runbooks, ok)
    return {e["id"]: e for e in entries}


def check_package(e, budgets, fis, runbooks, ok):
    """Refuse one game-day entry off its shape through `ok`, which names the catalog in the refusal."""
    name, hypothesis, oracle, injection, restoration = (e[k] for k in ("id", "hypothesis", "oracle", "injection",
                                                                       "restoration"))
    ok(e["mode"] == GAMEDAY_MODES[name], f"{name} mode is not {GAMEDAY_MODES[name]}, the mode GAMEDAY_MODES fixes")
    ok(e["class"] is None or filled(e["class"]), f"{name} class is neither null nor a text")
    ok(filled(e["claim"]) and texts(e["not_claimed"]) and all(map(filled, e["not_claimed"])),
       f"{name} claim and not_claimed")
    ok(texts(e["items"]) and all(map(filled, e["items"])), f"package {name} grades no item")
    ok(isinstance(hypothesis, list) and all(
        isinstance(h, dict) and set(h) == {"clause", "bound", "items"} and filled(h["clause"])
        and (h["bound"] is None or isinstance(h["bound"], str) and h["bound"] in budgets) and texts(h["items"])
        for h in hypothesis) and {i for h in hypothesis for i in h["items"]} == set(e["items"]),
       f"{name} hypothesis is no clause list whose bounds are budget ids or null and whose items cover the package's")
    bounds = {(h["bound"], i) for h in hypothesis if h["bound"] is not None for i in h["items"]}
    ok(bounds == GAMEDAY_BOUNDS.get(name, set()), f"{name} binds the budgets {sorted(bounds)} to its items, not the "
       f"bindings {sorted(GAMEDAY_BOUNDS.get(name, set()))} GAMEDAY_BOUNDS fixes")
    profile = injection.get("profile") if isinstance(injection, dict) else None
    row = fis["profiles"].get(profile) if isinstance(profile, str) else None
    action = GAMEDAY_ACTIONS.get(name)
    ok(isinstance(injection, dict) and set(injection) == {"action", "profile"} and filled(injection["action"])
       and (profile is None if action is None else row is not None and row.get("action") == action
            and action in fis["eligible_types"]),
       f"{name} injection is no action with " + (
           f"a fault-injection profile of the action {action} GAMEDAY_ACTIONS fixes" if action
           else "a null profile, the one GAMEDAY_ACTIONS fixes"))
    ok(isinstance(oracle, dict) and set(oracle) == {"reach", "expected"} and all(map(filled, oracle.values())),
       f"{name} oracle names no reach of its intended fault and no expected outcome")
    ok(texts(e["guardrail"]) and all(map(filled, e["guardrail"])), f"{name} names no abort guardrail")
    ok(name not in HOST_STOPS or set(HOST_GUARD) <= set(e["guardrail"]), f"{name} stops or restarts hosts, a "
       f"partition or an AZ without the abort guardrails {HOST_GUARD}")
    ok(isinstance(restoration, dict) and set(restoration) == {"class", "steps"}
       and restoration["class"] in RESTORATIONS and filled(restoration["steps"]),
       f"{name} restoration is no class of {list(RESTORATIONS)} with its steps")
    ok(name not in HOST_STOPS or restoration["class"] != "automatic", f"{name} stops or restarts hosts, which stay "
       "down until an operator step, so its restoration is not automatic")
    ok(e["mode"] != "tabletop" or (profile, restoration["class"]) == (None, "automatic"),
       f"{name} is a tabletop, which injects no fault and changes no state")
    ok(texts(e["prerequisites"]) and all(map(filled, e["prerequisites"])) and len(e["prerequisites"])
       == GAMEDAY_PREREQUISITES[name], f"{name} prerequisites are not {GAMEDAY_PREREQUISITES[name]} distinct texts")
    ok(isinstance(e["runbooks"], list) and all(map(filled, e["runbooks"])) and set(e["runbooks"]) <= runbooks,
       f"{name} names a runbook the index lacks")
    ok(e["judge"] == GAMEDAY_JUDGES.get(name), f"{name} judge is not {GAMEDAY_JUDGES.get(name)!r}, the owning judge "
       "GAMEDAY_JUDGES fixes: a package names its owning judge by the receipt's key, that of the judge `judge` reruns "
       "over its records, or null when none does")


def package_digest(e, rule, budgets, fis):
    """`canonical` of the entry without its `judge` with the catalog's run rule, the budgets its clauses name and, for a
    package that names a fault-injection profile, the profile's row and the manifest fields the controller reads for it
    (its action's eligible volume types, the production I/O timeout and the latency bounds), so a change to any of them
    stales only the run records of the packages that read it. The `judge` names who grades the run, which the run's
    records leave unchanged."""
    bounds = sorted({h["bound"] for h in e["hypothesis"] if h["bound"] is not None})
    row = fis["profiles"].get(e["injection"]["profile"])
    injection = row and {"row": row, "eligible_types": fis["eligible_types"].get(row["action"]),
                         "production_timeout_io_us": fis.get("production_timeout_io_us"), "bounds": fis.get("bounds")}
    entry = {k: v for k, v in e.items() if k != "judge"}
    return mf.canonical({"entry": entry, "run_rule": rule, "budgets": {b: budgets[b] for b in bounds},
                         "profile": injection})


def check_gamedays(record, ctx):
    """Refuse a package whose items are not the items citing it, whose class is none of its items' classes, that a
    class citing it does not grade or a class it grades does not cite under its kind, whose bounded clause grades a
    floor item, whose safety floor items are not the ones GAMEDAY_SAFETY fixes, that is a tabletop grading a floor
    item, or that is a tabletop, a rehearsal that lists a runbook or a package whose oracle reads the runbook index and
    grades an item no runbook change invalidates; return each entry's mode, kind, digest and blocking reasons, and the
    gamedays and budgets reasons."""
    packages = ctx["packages"]
    if packages is None:
        return {}, {"budgets": [f"the game-day catalog {PINS['gamedays_sha256'][0]} is absent, so no budget value is "
                                "set"]}
    items = {i["id"]: i for i in record["items"]}
    for name, e in packages.items():
        cite, kind = f"{GAMEDAY}:{name}", MODE_KINDS[e["mode"]]
        citing_items = [i for i in record["items"] if i["source"] == cite]
        graded = sorted(i["id"] for i in citing_items)
        need(sorted(e["items"]) == graded, f"package {name} grades {sorted(e['items'])}, but the items citing it are "
             f"{graded}")
        classes = sorted({i["class"] for i in citing_items} - {None})
        need(e["class"] in classes if e["class"] is not None else not classes, f"{name} names class {e['class']}, "
             f"but its items grade the classes {classes}")
        for c, row in record["classes"].items():
            cited = any(cite in cites for cites in row["evidence"].values())
            need(not cited or c in classes, f"class {c} cites {cite}, which grades items of {classes} only")
            need(c not in classes or cite in row["evidence"].get(kind, []), f"class {c} holds items {name} grades "
                 f"and cites it under no {kind} cell")
        floored = sorted({i for h in e["hypothesis"] if h["bound"] is not None for i in h["items"]
                          if items[i]["floor"] is not None})
        need(not floored, f"{name} bounds a clause that grades the floor items {floored}: a missed budget is a gap an "
             "exception may cover")
        need(e["mode"] != "tabletop" or all(items[i]["floor"] is None for i in e["items"]), f"{name} is a tabletop "
             "and grades a floor item")
        held, fixed = sorted(i for i in e["items"] if items[i]["floor"] == "safety"), GAMEDAY_SAFETY.get(name, [])
        need(held == fixed, f"{name} holds the safety floor items {held}, not the items {fixed} GAMEDAY_SAFETY fixes: "
             "no exception covers a staged safety failure")
        unbound = [i for i in e["items"] if "runbook" not in items[i]["invalidators"]]
        for reads, why in ((e["mode"] == "tabletop", f"{name} is a tabletop of a runbook"),
                           (e["mode"] == "rehearsal" and bool(e["runbooks"]),
                            f"{name} rehearses the runbooks {e['runbooks']}"),
                           (RUNBOOK_INDEX in e["oracle"]["expected"], f"{name}'s oracle reads the runbook index")):
            need(not (reads and unbound), f"{why}, and its items {unbound} lack the runbook invalidator")
        owed = ["guardrail", *(["manifest"] if e["injection"]["profile"] is not None else [])]
        unlabeled = [i for i in e["items"] if not set(owed) <= set(items[i]["invalidators"])]
        need(not unlabeled, f"{name} items {unlabeled} lack the invalidators {owed} of a package's run")
    rule, budgets, fis = ctx["gamedays"]["run_rule"], ctx["gamedays"]["budgets"], ctx["fis"]
    blocked = {name: [*(p for p in e["prerequisites"] if TBD in p),
                      *(["it names no runbook to walk"] if e["mode"] == "tabletop" and not e["runbooks"] else []),
                      *(f"budget {b} is null" for b in dict.fromkeys(h["bound"] for h in e["hypothesis"])
                        if b is not None and budgets[b]["value"] is None)]
               for name, e in packages.items()}
    unpinned = record["pins"]["gamedays_sha256"] is None
    reasons = {"gamedays": [f"{name} is blocked: {why}" for name, held in blocked.items() for why in held],
               "budgets": [*(["pin gamedays_sha256 is null, so the record pins no budget value"] if unpinned else []),
                           *(f"budget {b} is null" for b, v in budgets.items() if v["value"] is None)]}
    return {name: {"mode": e["mode"], "kind": MODE_KINDS[e["mode"]], "digest": package_digest(e, rule, budgets, fis),
                   "blocked": blocked[name]} for name, e in packages.items()}, reasons


def check(record, ctx):
    """Raise Refusal at the first rule `record` breaks; return the check's report."""
    need(isinstance(record, dict) and set(record) == KEYS, f"keys are not {sorted(KEYS)}")
    need(record["record"] == "failover-readiness" and gate.integer(record["version"], 1), "record kind and version")
    parent, acceptance_parent = record["parent"], ctx["acceptance"]["parent"]
    need(isinstance(parent, dict) and set(parent) == PARENT_KEYS, f"parent keys are not {sorted(PARENT_KEYS)}")
    need(parent["digest"] == acceptance_parent["digest"] and parent["specification"] == acceptance_parent["contract"],
         "parent specification is not #120 at the acceptance record's contract pin, or its digest description differs")
    plan = parent["plan"]
    need(isinstance(plan, dict) and set(plan) == PLAN_KEYS, f"parent plan keys are not {sorted(PLAN_KEYS)}")
    need(plan["issue"] == "#255" and mf.digest(plan["body_sha256"]), "parent plan is not #255 at a body SHA-256")
    check_pins(record, ctx)
    need(record["kinds"] == list(KINDS), f"kinds are not {list(KINDS)}")
    alarms = check_alarms(ctx)
    statuses, cross_check, runbook_reasons = check_runbooks(record, ctx, alarms)
    check_fis(ctx)
    packages = check_gameday_catalog(ctx, set(statuses))
    ctx = {**ctx, "packages": packages}
    classes = check_classes(record, ctx)
    items, item_reasons = check_items(record, ctx, set(statuses))
    gamedays, staged = check_gamedays(record, ctx)
    judged = {"monitors": monitors(alarms)}
    for reasons in (runbook_reasons, check_launch(record), item_reasons, staged):
        for name, whys in reasons.items():
            judged.setdefault(name, []).extend(whys)
    found = check_gates(record, ctx, judged)
    for name, reason in STANDING.items():
        if not record["gates"][name]["lifted"] and record["pins"][STANDING_PINS[name]] is not None:
            found.setdefault(name, []).append(reason)
    found = {name: found[name] for name in GATES if name in found}
    return {"gates": [name for name, g in record["gates"].items() if not g["lifted"]], "open": found, **classes,
            **items, "gamedays": gamedays, "runbooks": statuses, "alarm_cross_check": cross_check,
            "verdict": "NOT READY"}


def check_inputs(inputs, record, ctx):
    """Refuse an inputs file off the shape `judge` reads."""
    ok = functools.partial(need, what="inputs file")
    ok(isinstance(inputs, dict) and set(inputs) <= INPUT_KEYS and "revision" in inputs, f"keys within {INPUT_KEYS}")
    ok(isinstance(inputs["revision"], str) and mf.COMMIT.fullmatch(inputs["revision"]), "no 40-hex revision")
    ok(inputs.get("date") is None or dated(inputs["date"]), "date is no YYYY-MM-DD")
    ok(all(inputs.get(k) is None or text(inputs[k]) for k in ("acceptance", "hit_gate")), "acceptance and hit_gate "
       "name files")
    lanes = inputs.get("lanes", [])
    ok(isinstance(lanes, list) and all(isinstance(x, dict) and set(x) == {"job", "module", "evidence"}
                                       and text(x["job"]) and (x["module"] is None or text(x["module"]))
                                       and text(x["evidence"]) for x in lanes)
       and len({(x["job"], x["module"]) for x in lanes}) == len(lanes), "lanes are no distinct {job, module, evidence}")
    fis = inputs.get("fis", {})
    ok(isinstance(fis, dict) and set(fis) <= set(ctx["fis"]["profiles"]) and all(
        isinstance(v, dict) and set(v) == {"episode", "lane"} and text(v["episode"])
        and (v["lane"] is None or text(v["lane"])) for v in fis.values()),
       "fis maps fault-injection profile names to {episode, lane} receipt files, the lane null only before a launch")
    gamedays = inputs.get("gamedays", [])
    ok(isinstance(gamedays, list) and all(
        isinstance(g, dict) and g.get("id") in GAMEDAYS
        and set(g) == GAMEDAY_INPUT_KEYS | (RERUN_KEYS if g["id"] == RERUN else set())
        and mf.digest(g["package_sha256"]) and mf.digest(g["catalog_sha256"]) and text(g["record"])
        and (g["id"] != RERUN or mf.digest(g["seal_sha256"]) and (g["evidence"] is None or text(g["evidence"])))
        for g in gamedays) and len({g["id"] for g in gamedays}) == len(gamedays),
       "gamedays are no distinct {id, package_sha256, catalog_sha256, record} of GD-1 to GD-14, a "
       f"{RERUN} entry with its seal_sha256 and its evidence directory or null")
    runbooks = inputs.get("runbooks", {})
    held = {e["id"] for e in read_index(ctx["files"]["runbooks_sha256"])[0]}
    unknown = sorted(set(runbooks) - held) if isinstance(runbooks, dict) else []
    ok(isinstance(runbooks, dict) and not unknown and all(text(v) for v in runbooks.values()),
       f"runbooks map runbook index ids to rehearsal record files; {unknown} are no index ids")
    reviewed = {i["id"] for i in record["items"] if i["source"] == "review"}
    reviews = inputs.get("reviews", [])
    ok(isinstance(reviews, list) and all(
        isinstance(r, dict) and set(r) == REVIEW_KEYS and r["item"] in reviewed and filled(r["reviewer"])
        and isinstance(r["revision"], str) and mf.COMMIT.fullmatch(r["revision"]) and dated(r["date"])
        and mf.digest(r["artifact_sha256"]) and r["grade"] in REVIEW_GRADES and filled(r["reason"])
        for r in reviews) and len({r["item"] for r in reviews}) == len(reviews),
       f"reviews are no distinct {sorted(REVIEW_KEYS)} of items whose source is review, each with a named reviewer "
       f"and reason, a 40-hex revision and a grade of {list(REVIEW_GRADES)}")
    exceptions = inputs.get("exceptions", [])
    ok(isinstance(exceptions, list) and all(isinstance(e, dict) and "item" in e for e in exceptions),
       "exceptions are no list of objects naming an item")


def graded(grade, reason, identity=None, **extra):
    return {"grade": grade, "reason": reason, "identity": identity, **extra}


def unusable(ev, absent):
    """MISSING for absent evidence, UNVERIFIED for evidence its owning judge refused, with the digests of the bytes
    read before the refusal, else None."""
    if ev is None:
        return graded("MISSING", absent)
    return graded("UNVERIFIED", ev["missing"], {"read": ev["read"]} if ev.get("read") else None) \
        if "missing" in ev else None


def bound(evidence, revision, identity=None):
    """UNVERIFIED when `evidence` names no revision, STALE when it names another than `revision`, else None."""
    cited, identity = evidence.get("revision"), identity or evidence.get("identity")
    if not (isinstance(cited, str) and mf.COMMIT.fullmatch(cited)):
        return graded("UNVERIFIED", f"the evidence names no 40-hex revision: {cited!r}", identity)
    return None if cited == revision else graded("STALE", f"the evidence names revision {cited}, not {revision}",
                                                 identity)


def independent(run):
    """Whether a tabletop run record names an executor and an author who differ, compared as runbook rehearsals are."""
    return filled(run.get("executor")) and filled(run.get("author")) and not same_person(run["executor"], run["author"])


def gameday_grade(item, entry, ev, revision, package):
    """One item's grade from its package's run record; `package` is the check report's entry, its digest and blocking
    reasons. The bindings decide first: a record of another mode or package id is refused and grades MISSING, one bound
    to another catalog definition or revision reads STALE, and one of another filled package UNVERIFIED. A record of a
    package with an owning judge is then refused or left unconfirmed by its function in GAMEDAY_CONFIRMS. Then a failed
    injection or an INVALID run grades MISSING, a run that did not complete UNVERIFIED, and a tabletop without an
    executor apart from its author UNVERIFIED. A rehearsal or tabletop objective for the item decides over a MET or
    PARTIAL summary, and a blocked package earns no VERIFIED."""
    if stopped := unusable(ev, f"no run record of {entry['id']}"):
        return stopped
    run, identity, digest = ev["record"], ev["identity"], package["digest"]
    if run.get("mode") != entry["mode"] or run.get("id") != entry["id"]:
        return graded("MISSING", f"a {run.get('mode')} record of {run.get('id')} offered for the {entry['mode']} "
                      f"package {entry['id']} is refused", identity)
    if {ev["input"]["catalog_sha256"], run.get("catalog_sha256")} != {digest}:
        return graded("STALE", f"the record names another catalog definition than the committed {entry['id']} "
                      f"package and its budgets, {digest}", identity)
    if stale := bound(run, revision, identity):
        return stale
    if run.get("package_sha256") != ev["input"]["package_sha256"]:
        return graded("UNVERIFIED", "the record names another filled package than the inputs entry", identity)
    confirms = GAMEDAY_CONFIRMS.get(entry["id"])
    refused, unconfirmed = confirms(ev, identity) if confirms else (None, None)
    if refused:
        return refused
    status, verdict = run.get("run_status"), run.get("verdict")
    if status == "FAILED_TO_INJECT" or verdict == "INVALID":
        return graded("MISSING", f"the run reads {status} {verdict}: the fault was not injected or the run is "
                      "invalid", identity)
    causal, objectives, reason = entry["mode"] == "causal", run.get("objectives"), f"{entry['id']} reads {verdict}"
    if not causal and verdict in ("MET", "PARTIAL") and objectives is not None:
        objective = objectives.get(item, verdict) if isinstance(objectives, dict) else None
        reason += f" and its objective for {item} reads {objective}"
        verdict = objective if objective in ("MET", "NOT_MET", "INVALID") else "INCONCLUSIVE"
    elif not causal and verdict == "PARTIAL":
        verdict = "INCONCLUSIVE"
    grade = VERDICT_GRADES.get((causal, verdict), "UNVERIFIED")
    if grade in ("FAILED", "MISSING"):
        return graded(grade, reason, identity)
    doubts = [*([f"the run reads {status}, not COMPLETED"] if status != "COMPLETED" else []),
              *([unconfirmed] if unconfirmed else []),
              *(["the tabletop names no executor apart from its author"]
                if entry["mode"] == "tabletop" and not independent(run) else []),
              *([f"the committed package is blocked: {package['blocked'][0]}"] if package["blocked"] else [])]
    return graded("UNVERIFIED", f"{reason}, but {'; '.join(doubts)}", identity) if doubts and grade == "VERIFIED" \
        else graded(grade, reason, identity)


def confirmation(ev, identity):
    """(refusal, doubt) of a RERUN run record against the seal its inputs entry pins and the game-day judge's rerun over
    the evidence that entry names. The refusal, a grade carrying `identity`, names the record's seal when it differs
    from the pinned `seal_sha256`, the evidence's seal when that differs, and the record's `run_status` and `verdict`
    beside the rerun's when a key of the record is absent from the rerun's record, or the reverse, or reads another
    canonical JSON value there. Either seal refusal grades MISSING; a record that differs from the rerun's grades FAILED
    when the rerun reads DISPROVEN and MISSING otherwise. The doubt, which demotes a VERIFIED grade to UNVERIFIED, is
    the reason no rerun confirms the record: no evidence named, an absent directory, the judge's refusal of it, or
    the rerun's exit against its own record's verdict. A
    record the rerun reproduces under the pinned seal gives (None, None)."""
    run, pinned, again = ev["record"], ev["input"]["seal_sha256"], ev["rerun"]
    seal = run.get("seal")
    stated = seal.get("sha256") if isinstance(seal, dict) else None
    if stated != pinned:
        return graded("MISSING", f"the record's seal {stated} differs from the seal_sha256 {pinned} its inputs entry "
                      "pins: the record is refused", identity), None
    if "missing" in again:
        return None, again["missing"]
    judged = again["record"]
    if (sealed := judged["seal"]["sha256"]) != pinned:
        return graded("MISSING", f"the evidence's seal {sealed} differs from the seal_sha256 {pinned} its inputs entry "
                      "pins: the collection was sealed again after the pinned seal, and the record is refused",
                      identity), None
    differ = [k for k in sorted({*run, *judged}) if k not in run or k not in judged
              or mf.canonical(run[k]) != mf.canonical(judged[k])]
    if differ:
        grade = "FAILED" if VERDICT_GRADES.get((True, judged["verdict"])) == "FAILED" else "MISSING"
        return graded(grade, f"the record states {run.get('run_status')} {run.get('verdict')} and the game-day judge's "
                      f"rerun over the evidence reads {judged['run_status']} {judged['verdict']}: the record differs "
                      f"from the rerun's in {differ} and is refused", identity), None
    return None, None


# Per package with an owning judge, the function `gameday_grade` confirms its run record by: (refusal, doubt) of the
# record against that judge's rerun. A package named here is the only kind whose run record reads VERIFIED.
GAMEDAY_CONFIRMS = {RERUN: confirmation}
if set(GAMEDAY_CONFIRMS) != set(GAMEDAY_JUDGES):
    raise SystemExit("GAMEDAY_JUDGES and GAMEDAY_CONFIRMS name different packages: a package has an owning judge "
                     "exactly where a function confirms its run record by that judge's rerun")


def exit_code(child, options=0):
    """The exit code of the started `child`, read by one wait of this process, or None where that wait finds no child:
    SIGCHLD's disposition discarded the status or another wait took it. `Popen.wait` reads such a child as exit 0.
    With `options` os.WNOHANG the wait returns at once, and a child that still runs gives None and keeps
    `child.returncode` None."""
    try:
        pid, status = os.waitpid(child.pid, options)
    except ChildProcessError:
        child.returncode = 0
        return None
    except BaseException:
        child.kill()
        child.wait()
        raise
    if pid:
        child.returncode = os.waitstatus_to_exitcode(status)
    return child.returncode


def rerun(evidence, catalog, fis):
    """The game-day judge's record of the evidence directory `evidence` under the parsed game-day catalog and
    fault-injection profiles, as {record, identity, image_sha256}; or {missing: reason} when `evidence` is None or
    absent, and {missing: reason, image_sha256} when the judge refuses the directory, fails on it or exits against its
    record's verdict. The tool exits 0 on a HELD record and 1 on any other, and a record is admitted at that pair
    alone. At exit 2 the refusal passed on is the standard error from the first line that starts with
    `gameday-judge: ` to its end: a name the tool quotes can hold a line feed, and the one line the tool writes
    ahead of that line, the usage line of a refused command line, quotes no name, so no name moves the refusal's
    start. The rerun starts GAMEDAY_COMMAND
    with no standard input, no deadline and neither BASH_ENV nor SHELLOPTS of this process, so the launcher's shell
    reads no startup file and traces no argument onto standard error, and reads the child's
    wait status itself: a wait that finds no child gives {missing: reason, image_sha256: None}. The launcher builds the
    tool for this call alone, in a directory inside the scratch directory of mode 0700 that this call makes under the
    checkout's `target` and removes; the catalog, the profiles and the tool's record stand there as well.
    `image_sha256` is the SHA-256 the tool printed of its running image, or None where its standard output is no such
    line or the exit status is 126 or 127, at which no tool ran."""
    if evidence is None:
        return {"missing": "the inputs entry names no evidence directory, so no rerun of the game-day judge confirms "
                           "the record"}
    if not os.path.lexists(evidence):
        return {"missing": f"the evidence directory {evidence!r} is absent, so no rerun of the game-day judge confirms "
                           "the record"}
    if signal.getsignal(signal.SIGCHLD) == signal.SIG_IGN:
        return {"missing": "SIGCHLD is ignored, so the game-day judge's exit status cannot be read and no rerun "
                           "confirms the record"}
    scratch = None
    try:
        os.makedirs(ROOT / "target", exist_ok=True)
        mask = os.umask(0o077)
        try:
            scratch = tempfile.mkdtemp(prefix="readiness-rerun-", dir=ROOT / "target")
            os.mkdir(build := os.path.join(scratch, "build"))
        finally:
            os.umask(mask)
        named = {}
        for name, value in (("catalog", catalog), ("profiles", fis)):
            named[name] = os.path.join(scratch, f"{name}.json")
            with open(named[name], "x", encoding="utf-8") as out:
                json.dump(value, out)
        written = os.path.join(scratch, "record.json")
        with tempfile.TemporaryFile(dir=scratch) as out, tempfile.TemporaryFile(dir=scratch) as err:
            child = subprocess.Popen((*GAMEDAY_COMMAND, "--fresh-build", build, GAMEDAY_TOOL, f"--evidence={evidence}",
                                      f"--record={written}", f"--catalog={named['catalog']}",
                                      f"--profiles={named['profiles']}", "--identity"),
                                     stdin=subprocess.DEVNULL, stdout=out, stderr=err,
                                     env={name: value for name, value in os.environ.items()
                                          if name not in ("BASH_ENV", "SHELLOPTS")})
            if (code := exit_code(child)) is None:
                return {"missing": "the game-day judge's exit status was lost, so no rerun confirms the record",
                        "image_sha256": None}
            out.seek(0)
            err.seek(0)
            printed, said = IMAGE_LINE.fullmatch(out.read()), err.read().decode("utf-8", "backslashreplace")
        image = {"image_sha256": printed.group(1).decode() if printed and code not in (126, 127) else None}
        said = said[:-1] if said.endswith("\n") else said
        last = said[said.rfind("\n") + 1:]
        if code == 2:
            start = REFUSAL_START.search(said)
            whole = said[start.start():] if start else last
            refused = REFUSAL_LINE.fullmatch(whole)
            return {"missing": f"the game-day judge refuses the evidence directory {evidence!r}: "
                               f"{refused.group(1) if refused else whole}", **image}
        if code in (0, 1) and (record := judged_record(written)):
            if (code == 0) != (record["verdict"] == "HELD"):
                return {"missing": f"the game-day judge's exit {code} contradicts its record's verdict "
                                   f"{record['verdict']}", **image}
            return {"record": record, "identity": {"seal_sha256": record["seal"]["sha256"],
                                                   "run_status": record["run_status"], "verdict": record["verdict"]},
                    **image}
        return {"missing": f"the game-day judge fails on the evidence directory {evidence!r}: exit {code}: "
                           f"{last}", **image}
    finally:
        if scratch is not None:
            shutil.rmtree(scratch)


def judged_record(path):
    """The run record the tool wrote at `path`, or None when it is unreadable, no JSON object, or lacks the seal's
    digest, `run_status` or `verdict` as text."""
    try:
        record = parse(gate.read_file(path, "the game-day judge's record", sys.maxsize), "the game-day judge's record")
    except FAULTS:
        return None
    if not isinstance(record, dict) or not isinstance(record.get("seal"), dict):
        return None
    texts = (record.get("run_status"), record.get("verdict"), record["seal"].get("sha256"))
    return record if all(isinstance(t, str) for t in texts) else None


def failed_injection(section):
    """Whether a fault-injection episode reads FAILED_TO_INJECT or INVALID, the outcomes that need no lane receipt."""
    return section["status"] == "FAILED_TO_INJECT" or section["verdict"] == "INVALID"


def lane_events(section):
    """The `observed` events a lane receipt's cases record, each an object; a case or event of another shape holds
    none."""
    cases = section.get("cases")
    return [event for case in (cases if isinstance(cases, list) else []) if isinstance(case, dict)
            for event in (case["observed"] if isinstance(case.get("observed"), list) else [])
            if isinstance(event, dict) and event.get("kind") == "observed"]


def witnessed(section, events):
    """Whether the lane receipt's `events` witness the fault window the episode names. Each event's `after` holds the
    controller's latest mark when the lane appended it, so a timeout whose mark is the window's start followed the
    fault's start, restored bytes whose mark is the window's end followed the fault's end, and a stop whose mark is
    still the start preceded that end. The window holds when the first such timeout precedes the end mark and
    restored bytes follow it, or when the stop the episode names under the fault follows that timeout."""
    window = section.get("effect_window")
    start, end = (window.get("start_ordinal"), window.get("end_ordinal")) if isinstance(window, dict) else (None, None)

    def past(name, mark):
        return [e["ordinal"] for e in events if e.get("name") == name and gate.integer(e.get("ordinal"))
                and gate.integer(mark) and isinstance(e.get("after"), dict)
                and gate.integer(e["after"].get(FIS_ROLE)) and e["after"][FIS_ROLE] == mark]

    timeouts, stop = past("timeout", start), section.get("stop_under_fault")
    if not timeouts:
        return False
    return bool(gate.integer(end) and end > min(timeouts) and past("restored", end)) or (
        gate.integer(stop) and stop > min(timeouts) and stop in past("stop", start))


def held_doubts(section, ev):
    """Why a HELD episode stays unverified: no release proof, a fault window the lane receipt's observed events do
    not witness, custody in doubt, or no binding to the lane receipt bytes, the hardware manifest, and the pinned
    fault-injection profile and manifest file it was judged against."""
    manifest = section.get("hardware_manifest")
    return [*(["records no release proof"] if section.get("release_proof") is not True else []),
            *(["names a fault window its lane receipt's observed events do not witness"]
              if not witnessed(section, ev["observed"]) else []),
            *(f"records {k}" for k in FIS_DOUBTS if section.get(k)),
            *(["names another manifest than its lane receipt ran under"] if not isinstance(manifest, dict)
              or manifest.get("sha256") != ev["lane_manifest"] else []),
            *(["names no SHA-256 of the lane receipt judged here"]
              if section.get("lane_receipt_sha256") != ev["identity"]["lane_sha256"] else []),
            *(["names no digest of the pinned fault-injection profile"]
              if section.get("profile_sha256") != ev["profile_sha256"] else []),
            *(["names no SHA-256 of the pinned fault-injection manifest file"]
              if section.get("fis_profiles_sha256") != ev["fis_profiles_sha256"] else [])]


def fis_grade(ev, revision):
    """One fault-injection item's grade. A lane receipt bound to another revision, fault or manifest than the pinned
    ones reads STALE; then a failed injection or an INVALID episode grades MISSING, DISPROVEN FAILED, a lane the
    hardware judge refuses UNVERIFIED, and a HELD episode VERIFIED only once it completed, or the controller's own abort
    stopped it, with no doubt `held_doubts` names."""
    if stopped := unusable(ev, "no fault-injection episode"):
        return stopped
    section, identity = ev["episode"], ev["identity"]
    status, verdict = section["status"], section["verdict"]
    if ev["lane"]:
        if stale := bound(ev, revision, identity):
            return stale
        if ev["drift"]:
            return graded("STALE", "; ".join(ev["drift"]), identity)
    if failed_injection(section):
        return graded("MISSING", f"the episode reads {status} {verdict}, so it reads MISSING", identity)
    if verdict == "DISPROVEN":
        return graded("FAILED", f"the episode reads DISPROVEN: {section.get('first_failure')}", identity)
    if ev["reasons"]:
        return graded("UNVERIFIED", f"the hardware lane judge refuses its receipt: {ev['reasons'][0]}", identity)
    if status != "COMPLETED" and (status, section.get("abort")) != ("HALTED", "stopped"):
        return graded("UNVERIFIED", f"the episode reads {status}, neither COMPLETED nor stopped by its own abort",
                      identity)
    if verdict == "HELD" and (doubts := held_doubts(section, ev)):
        return graded("UNVERIFIED", f"the HELD episode {'; '.join(doubts)}", identity)
    return graded(VERDICT_GRADES.get((True, verdict), "UNVERIFIED"), f"the episode reads {verdict}", identity)


def acceptance_stop(accepted, revision):
    """The grade an absent, refused or unbound acceptance receipt gives its cells, or None for one bound to
    `revision`."""
    return unusable(accepted, "no acceptance inputs") or bound(accepted, revision)


def acceptance_cell(accepted, cls, column, kind, revision):
    """The acceptance judge's (class, column, kind) cell as a grade: a refused or other-revision receipt grades its
    cells as it grades its items, and a column the judge demoted demotes a passing kind cell."""
    if stopped := acceptance_stop(accepted, revision):
        return stopped
    structural = accepted["receipt"]["classes"][cls]["columns"][column]["structural"]
    raw = structural["kinds"].get(kind, {}).get("verdict", "unrun")
    verdict, demotions = acc.demoted(raw, structural.get("reasons")), structural.get("reasons") or []
    reason = f"the acceptance cell reads {raw}" + (f", demoted by {demotions[0]}" if verdict != raw else "")
    return graded(CELL_GRADES.get(verdict, "UNVERIFIED"), reason, accepted["identity"])


def hit_stop(ev, revision):
    """The grade an absent, refused or unbound hit-gate receipt gives, or None for one whose candidate is
    `revision`."""
    return unusable(ev, "no hit-gate campaign") or bound({"revision": ev["receipt"].get("candidate")}, revision,
                                                         ev["identity"])


def handoff_of(ev, revision):
    """The preservation handoff of a hit-gate receipt bound to `revision`, or None."""
    return None if hit_stop(ev, revision) else ev["receipt"].get("handoff")


def hit_grade(ev, revision, publish):
    """The hit-latency grade. A preservation handoff decides the preservation floor, so latency reads FAILED only on a
    pacing handoff or a failed cell outside the `publish` phase, and otherwise stays undecided."""
    if stopped := hit_stop(ev, revision):
        return stopped
    receipt = ev["receipt"]
    verdict, pacing = receipt["verdict"], receipt.get("pacing") or {}
    reasons = [*receipt.get("reasons", []), pacing.get("reason")]
    if verdict == "handoff" and receipt.get("handoff"):
        failed = pacing.get("verdict") == "handoff" or any(
            c["verdict"] == "fail" for name, c in receipt["cells"].items() if name.split("/")[1] != publish)
        verdict = "fail" if failed else "inconclusive"
        reasons.append(f"preservation {receipt['handoff']['obligation']} hands off: {receipt['handoff']['reason']}")
    why = "; ".join(r for r in reasons if r)
    return graded(HIT_GRADES.get(verdict, "UNVERIFIED"), f"the hit gate reads {verdict}" + (f": {why}" if why else ""),
                  ev["identity"])


def runbook_grade(name, ctx, ev):
    """A runbook item's grade: STALE or DRAFT from the index check, MISSING with no supplied rehearsal record,
    UNVERIFIED with one that cannot be read, STALE with one whose bytes hash to another digest than the entry
    records, and VERIFIED only for a VERIFIED entry; an entry VERIFIED WITH LIMITATIONS reads UNVERIFIED and names
    them, and so does an entry the rung rule holds without a live rung (`unlived`)."""
    status, supplied = ev["runbook_status"][name], ev["runbooks"].get(name)
    entry = next(e for e in read_index(ctx["files"]["runbooks_sha256"])[0] if e["id"] == name)
    recorded = entry["rehearsal"]
    identity = recorded and {"record_sha256": recorded["record_sha256"], "date": recorded["date"]}
    if status in ("STALE", "DRAFT"):
        return graded("STALE" if status == "STALE" else "UNVERIFIED", f"runbook {name} is {status}", identity)
    if stopped := unusable(supplied, f"no rehearsal record for runbook {name}"):
        return stopped
    if supplied["record_sha256"] != recorded["record_sha256"]:
        return graded("STALE", f"the supplied rehearsal record {supplied['record_sha256']} is not the one runbook "
                      f"{name} records", identity)
    if status != "VERIFIED":
        return graded("UNVERIFIED", f"runbook {name} is {status}: {'; '.join(entry['limitations'])}", identity)
    if unheld := [why for why in ev["runbook_open"] if why.startswith(unlived(name, status) + ",")]:
        return graded("UNVERIFIED", unheld[0], identity)
    return graded("VERIFIED", f"runbook {name} is {status}", identity)


def source_grade(item, record, ctx, ev, revision):
    """The grade of one applicable item from the evidence its source names."""
    source = item["source"]
    if source is None:
        return graded("MISSING", f"no source grades it yet; {item['gap_owner']} owns the gap")
    head, _, rest = source.partition(":")
    if source == "review":
        review = ev["reviews"].get(item["id"])
        if not review:
            return graded("MISSING", "no reviewer entry")
        identity = {k: review[k] for k in ("reviewer", "date", "artifact_sha256", "revision")}
        return {**(bound(review, revision, identity) or graded(review["grade"], review["reason"], identity)),
                "reviewer_graded": True}
    if head == "gate":
        if rest == PRESERVATION and (handoff := handoff_of(ev["hit_gate"], revision)):
            return graded("FAILED", f"the hit gate at the revision hands off preservation {handoff['obligation']}: "
                          f"{handoff['reason']}", ev["hit_gate"]["identity"])
        if not record["gates"][rest]["lifted"]:
            return graded("MISSING", f"gate {rest} is open")
        publish = ctx["document"]["qualification"]["pacing"]["phase"]
        if rest == REAL_PATH and (hit := hit_grade(ev["hit_gate"], revision, publish))["grade"] != "VERIFIED":
            return {**hit, "reason": f"gate {rest} is lifted, and the hit gate it qualifies reads {hit['grade']}: "
                                     f"{hit['reason']}"}
        return graded("VERIFIED", f"gate {rest} is lifted")
    if head == DELEGATE:
        cls, _, column = rest.partition("/")
        return acceptance_cell(ev["acceptance"], cls, column, item["kind"], revision)
    if head == "record":
        entry = ctx["catalog"][rest]
        lane = ev["lanes"].get((entry["job"], entry.get("module")))
        if lane is not None and (stopped := unusable(lane, "")):
            return stopped
        verdict, reasons, identity = acc.lane_verdict(rest, ev["lanes"], ctx["catalog"])
        if lane is not None and (stale := bound(lane, revision, identity)):
            return stale
        return graded(CELL_GRADES[verdict], "; ".join(reasons) or "credited", identity)
    if head == "runbook":
        return runbook_grade(rest, ctx, ev)
    if head == GAMEDAY:
        run = ev["gamedays"].get(rest)
        result = gameday_grade(item["id"], ctx["gamedays"]["entries"][GAMEDAYS.index(rest)], run, revision,
                               ev["packages"][rest])
        return result if unusable(run, "") else {**result, "run_record_graded": True}
    if source == "hit-gate":
        return hit_grade(ev["hit_gate"], revision, ctx["document"]["qualification"]["pacing"]["phase"])
    if head == "fis":
        return fis_grade(ev["fis"].get(rest), revision)
    raise Refusal(f"item {item['id']} cites {source}, which no grader reads")


def dated_source(source):
    """Whether `source` yields dated evidence, which ages: a reviewer entry, a game-day run record, a runbook
    rehearsal."""
    return source == "review" or (source or "").startswith(DATED)


def grade_item(item, record, ctx, ev, inputs):
    """One item's grade. Dated evidence ages against the inputs `date` once the item sets `max_age_days`, and an aged
    result keeps its identity and reviewer mark; other evidence binds by revision and digest only. Aging demotes only
    a VERIFIED grade, and a VERIFIED grade aging leaves passes through `unjudged`."""
    applicability = item["applicability"]
    if applicability != "applicable":
        return graded("NOT APPLICABLE", applicability["not_applicable"]) if applicability["approver"] else graded(
            "MISSING", "its not-applicable reason awaits an approver")
    result = source_grade(item, record, ctx, ev, inputs["revision"])
    age, today = item["max_age_days"], inputs.get("date")
    if result["grade"] != "VERIFIED" or age is None or not dated_source(item["source"]):
        return unjudged(result, item)
    when = (result.get("identity") or {}).get("date")
    if today is None or when is None:
        return {**result, "grade": "UNVERIFIED", "reason": "the inputs or the evidence name no date to age it by"}
    days = (datetime.date.fromisoformat(today) - datetime.date.fromisoformat(when)).days
    if days < 0:
        return {**result, "grade": "UNVERIFIED",
                "reason": f"the evidence is dated {when}, after the judging day {today}"}
    return {**result, "grade": "STALE", "reason": f"the evidence of {when} is older than {age} days"} if days > age \
        else unjudged(result, item)


def unjudged(result, item):
    """`result`, or UNVERIFIED marked `unjudged` when it reads VERIFIED from the run record of a package that
    GAMEDAY_CONFIRMS names no confirming function for, which `check` holds to the packages whose catalog entry names
    no owning judge: the producer's verdict stands unconfirmed by any script's reading of the run's records."""
    head, _, name = (item["source"] or "").partition(":")
    if result["grade"] != "VERIFIED" or head != GAMEDAY or name in GAMEDAY_CONFIRMS:
        return result
    return {**result, "grade": "UNVERIFIED", "unjudged": True,
            "reason": f"{result['reason']}, unjudged: no script under scripts/ re-derives {name}'s result from its run "
                      "records, so the producer's verdict is not verified"}


def worst(grades):
    return max(grades, key=ORDER.index) if grades else "MISSING"


def class_cells(record, items, ev, revision):
    """Per class row its cells by evidence kind: the worst grade of the kind's citations by ORDER, EXCLUDED, or
    MISSING with the citations that grade nothing, and under `unjudged` the cited items marked so. An acceptance
    citation reads the columns the acceptance record cites under the kind, and a delegated row adds the acceptance
    judge's class verdict, its budget half included."""
    cells = {}
    for name, c in record["classes"].items():
        row = {}
        for kind in KINDS:
            if kind in c["excluded"]:
                row[kind] = {"grade": "EXCLUDED", "reason": c["excluded"][kind]["reason"]}
                continue
            grades, empty, unjudged_items = [], [], []
            for cite in c["evidence"].get(kind, []):
                if cite.startswith(f"{DELEGATE}:"):
                    columns = ev["acceptance_record"]["classes"][name]["evidence"].get(kind, {})
                    found = [acceptance_cell(ev["acceptance"], name, column, kind, revision)["grade"]
                             for column in columns]
                else:
                    cited = {n: i for n, i in items.items() if i["source"] == cite and i["class"] == name
                             and i["kind"] == kind}
                    found = [i["grade"] for i in cited.values()]
                    unjudged_items += [n for n, i in cited.items() if i.get("unjudged")]
                grades += found or ["MISSING"]
                empty += [] if found else [cite]
            row[kind] = {"grade": worst(grades), "citations": c["evidence"].get(kind, []),
                         **({"ungraded": empty} if empty else {}),
                         **({"unjudged": unjudged_items} if unjudged_items else {})}
        if c["delegated"] == DELEGATE:
            stopped = acceptance_stop(ev["acceptance"], revision)
            if stopped:
                row["acceptance_verdict"] = {"grade": stopped["grade"], "reason": stopped["reason"]}
            else:
                raw = ev["acceptance"]["receipt"]["classes"][name]["verdict"]
                row["acceptance_verdict"] = {"grade": CELL_GRADES.get(raw, "UNVERIFIED"),
                                             "reason": f"the acceptance class reads {raw}"}
        cells[name] = row
    return cells


def register(exceptions, record, items, today):
    """Each supplied exception's declared fields with its state: accepted, or rejected with the first reason."""
    floors = {i["id"] for i in record["items"] if i["floor"]}
    risk, launch = record["authority"]["risk"], record["authority"]["launch"]
    out = []
    for e in exceptions:
        missing = sorted(k for k in EXCEPTION_KEYS if not filled(e.get(k)))
        if missing:
            state = f"rejected: incomplete, it lacks {missing}"
        elif set(e) != EXCEPTION_KEYS:
            state = f"rejected: it holds keys {sorted(set(e) - EXCEPTION_KEYS)} outside {sorted(EXCEPTION_KEYS)}"
        elif not dated(e["expiry"]):
            state = "rejected: its expiry is no YYYY-MM-DD"
        elif e["item"] not in items:
            state = "rejected: it names no item"
        elif e["item"] in floors:
            state = "rejected: the item is a floor, which no exception covers"
        elif items[e["item"]]["grade"] in RESOLVED:
            state = "rejected: the item is resolved"
        elif today is None:
            state = "rejected: the inputs name no date to check its expiry by"
        elif e["expiry"] < today:
            state = f"rejected: it expired on {e['expiry']}"
        # The approver equals the risk authority's text exactly, and the two separation checks after it set case and
        # surrounding space aside, so each comparison rejects a handle in doubt.
        elif e["approver"] != risk:
            state = "rejected: its approver is not the risk authority"
        elif same_person(e["approver"], e["risk_owner"]):
            state = "rejected: its approver approves its own risk"
        elif filled(launch) and same_person(e["approver"], launch):
            state = "rejected: its approver is the launch authority, who may not be the only accepter of the risk"
        else:
            state = "accepted"
        out.append({**{k: e[k] if text(e.get(k)) else None for k in sorted(EXCEPTION_KEYS) if k in e},
                    "state": state})
    return out


def verdict(record, items, exceptions):
    """The recommended verdict from the items, the exceptions, the authority and the failure classes no row names,
    with its reasons."""
    covered = {e["item"] for e in exceptions if e["state"] == "accepted"}
    unresolved = [n for n, i in items.items() if i["grade"] not in RESOLVED and n not in covered]
    floors = [n for n in unresolved if items[n]["floor"]]
    others = [n for n in unresolved if not items[n]["floor"]]
    reasons = []
    if floors:
        reasons.append(f"floor items {floors} are unresolved")
    if others:
        reasons.append(f"items {others} are unresolved and no accepted exception covers them")
    reasons += [f"the authority gate is open: role {role} is null" for role, v in record["authority"].items()
                if v is None]
    reasons += [f"failure class {fc} has no class row: {why}" for fc, why in record["unmapped"].items()]
    if reasons:
        return "NOT READY", reasons
    return ("READY WITH EXPLICIT EXCEPTIONS", [f"accepted exceptions cover {sorted(covered)}"]) if covered else (
        "READY", [])


def objectives_of(ev):
    """The per-item objectives of a judged run record, empty when it was refused or names none as a map."""
    objectives = ev.get("record", {}).get("objectives")
    return objectives if isinstance(objectives, dict) else {}


def lift_contradictions(record, items, ev, revision):
    """Gate id -> why its lift contradicts the evidence the judge grades: the items LIFT_EVIDENCE selects for a
    standing gate or for `real-path` are unresolved, or no acceptance receipt bound to `revision` is accepted."""
    found = {}
    for name, judged_by in LIFT_EVIDENCE.items():
        unresolved = [n for n, i in items.items() if judged_by(n, i) and i["grade"] not in RESOLVED]
        if record["gates"][name]["lifted"] and unresolved:
            found[name] = f"gate {name} is lifted while its items {unresolved} are unresolved"
    accepted = ev["acceptance"]
    if record["gates"]["acceptance"]["lifted"] and (acceptance_stop(accepted, revision)
                                                    or not accepted["identity"]["accepted"]):
        found["acceptance"] = "gate acceptance is lifted while no acceptance receipt bound to the revision is accepted"
    return found


def valid_until(items, exceptions):
    """An inclusive upper bound on the recommendation: the earliest accepted exception expiry or age limit of dated
    VERIFIED evidence, or null when neither applies. An invalidator of an item, such as a new revision, ends it
    sooner."""
    limits = [e["expiry"] for e in exceptions if e["state"] == "accepted"]
    for i in items.values():
        when = (i.get("identity") or {}).get("date")
        if i["grade"] == "VERIFIED" and i["max_age_days"] is not None and dated_source(i["source"]) and when:
            try:
                limit = datetime.date.fromisoformat(when) + datetime.timedelta(days=i["max_age_days"])
            except OverflowError:
                limit = datetime.date.max
            limits.append(limit.isoformat())
    return min(limits, default=None)


def evidence_identity(v, shown=lambda v: v.get("identity")):
    """A judged piece of evidence's identity as `shown` projects it, or its refusal with the digests of the bytes read
    before it."""
    if not v:
        return None
    return {"refused": v["missing"], "read": v.get("read", {})} if "missing" in v else shown(v)


def judge(record, inputs, ctx, judges, record_sha256, inputs_sha256):
    """The readiness receipt of `inputs` under `record`, with `judges` re-deriving each piece of evidence."""
    report = check(record, ctx)
    check_inputs(inputs, record, ctx)
    revision = inputs["revision"]

    def judged(call, *args):
        seen = judges.seen
        seen.clear()
        try:
            return call(*args)
        except FAULTS as error:
            return {"missing": f"refused: {type(error).__name__}: {error}", "read": dict(seen)}

    lanes = {(x["job"], x["module"]): judged(judges.lane, x["job"], x["module"], x["evidence"], revision)
             for x in inputs.get("lanes", [])}
    ev = {"acceptance": inputs.get("acceptance") and judged(judges.acceptance, inputs["acceptance"]),
          "acceptance_record": ctx["acceptance"], "lanes": lanes,
          "hit_gate": inputs.get("hit_gate") and judged(judges.hit_gate, inputs["hit_gate"]),
          "fis": {p: judged(judges.fis, p, v, revision) for p, v in inputs.get("fis", {}).items()},
          "gamedays": {g["id"]: {"input": g, **judged(judges.gameday, g["record"]),
                                 **({"rerun": judged(judges.rerun, g["evidence"])} if g["id"] == RERUN else {})}
                       for g in inputs.get("gamedays", [])},
          "packages": report["gamedays"],
          "runbooks": {name: judged(judges.rehearsal, path) for name, path in inputs.get("runbooks", {}).items()},
          "runbook_status": report["runbooks"], "runbook_open": report["open"].get("runbooks", []),
          "reviews": {r["item"]: r for r in inputs.get("reviews", [])}}
    items = {i["id"]: {**grade_item(i, record, ctx, ev, inputs), "kind": i["kind"], "domain": i["domain"],
                       "class": i["class"], "floor": i["floor"], "source": i["source"],
                       "max_age_days": i["max_age_days"]} for i in record["items"]}
    exceptions = register(inputs.get("exceptions", []), record, items, inputs.get("date"))
    recommended, reasons = verdict(record, items, exceptions)
    gates = {name: report["open"].get(name, []) for name in report["gates"]}
    contradicted = lift_contradictions(record, items, ev, revision)
    graded_by = {g: {n["id"] for n in record["items"] if n["source"] == f"{GAMEDAY}:{g}"} for g in ev["gamedays"]}
    packages = {g: {"identity": evidence_identity(v), "refused": [
        f"objective {i} names an item {g} does not grade: a package grades only its own items, of its mode's kind"
        for i in objectives_of(v) if i not in graded_by[g]],
        **({"rerun": evidence_identity(v["rerun"])} if "rerun" in v else {})} for g, v in ev["gamedays"].items()}
    if (owning := owning_digests()) != OWNING_SHA256:
        raise Refusal(f"owning judges {sorted(n for n in OWNING if owning[n] != OWNING_SHA256[n])} changed while the "
                      "judge ran")
    image = ev["gamedays"].get(RERUN, {}).get("rerun", {}).get("image_sha256")
    return {"envelope": ENVELOPE, "record_sha256": record_sha256, "inputs_sha256": inputs_sha256,
            "judge_sha256": JUDGE_SHA256, "owning_judges_sha256": {**owning, GAMEDAY_TOOL: image},
            "pins": record["pins"],
            "revision": revision, "date": inputs.get("date"),
            "evidence": {"acceptance": evidence_identity(ev["acceptance"], lambda v: {
                             **v["identity"], "evidence": v["receipt"].get("evidence")}),
                         "lanes": {json.dumps(list(k)): evidence_identity(v, lambda v: {
                             key: v.get(key) for key in ("receipt_sha256", "judge_sha256", "revision")})
                             for k, v in lanes.items()},
                         "hit_gate": evidence_identity(ev["hit_gate"]),
                         "fis": {p: evidence_identity(v) for p, v in ev["fis"].items()}, "gamedays": packages},
            "items": items,
            "domains": {d: [n for n, i in items.items() if i["domain"] == d and i["grade"] not in RESOLVED]
                        for d in DOMAINS},
            "classes": class_cells(record, items, ev, revision), "gates": gates, "contradicted": contradicted,
            "exceptions": exceptions, "exception_register_sha256": mf.canonical(exceptions),
            "recommended_verdict": recommended, "reasons": reasons,
            "ready": recommended == "READY" and not gates and not contradicted,
            "valid_until": valid_until(items, exceptions),
            "authorization": "a recommendation only: a named human authorizes each wave in a separate artifact"}


def resolved(path, what):
    """`path` resolved, or a Refusal naming `what` for a path that does not resolve, such as a symbolic link loop."""
    try:
        return Path(path).resolve()
    except (OSError, RuntimeError, ValueError) as error:
        raise Refusal(f"{what} {path!r} does not resolve: {error}") from error


class Judges:
    """The owning judges, each re-deriving one kind of receipt from the files an inputs file names, read-only. `seen`
    holds the SHA-256 of each file the current call read, by path, so a refusal still names the bytes it refused;
    `opened` holds every file an adapter read and every package, comparison and sizing file the acceptance inputs file
    names, and `trees` every lane tree the run names, none of which `--output` may name."""

    def __init__(self, ctx, lane):
        self.ctx, self.lane_module, self.seen, self.opened, self.trees = ctx, lane, {}, set(), set()
        self.judged_manifest = None
        self.acc = acc.Judges(ctx["acceptance_ctx"], lane, ctx["log"])

    def read(self, path, what):
        data = gate.read_file(path, what)
        self.seen[str(path)] = hashlib.sha256(data).hexdigest()
        self.opened.add(Path(path).resolve())
        return data

    def tree(self, evidence):
        """The resolved lane evidence path `evidence`, recorded as a tree `--output` may not name."""
        root = resolved(evidence, "lane evidence")
        self.trees.add(root)
        return root

    def acceptance(self, path):
        raw = self.read(path, "acceptance inputs file")
        inputs = parse(raw, "acceptance inputs file")
        named = inputs if isinstance(inputs, dict) else {}
        lanes, files = named.get("lanes"), [named.get("sizing")]
        for key in ("packages", "comparisons"):
            files += named[key].values() if isinstance(named.get(key), dict) else []
        for x in lanes if isinstance(lanes, list) else []:
            if isinstance(x, dict) and text(x.get("evidence")):
                self.tree(x["evidence"])
        self.opened.update(resolved(file, "acceptance evidence file") for file in files if text(file))
        receipt = acc.judge(self.ctx["acceptance"], inputs, self.ctx["acceptance_ctx"], self.acc,
                            hashlib.sha256(self.ctx["files"]["acceptance_sha256"]).hexdigest(), self.seen[str(path)])
        return {"receipt": receipt, "revision": receipt["revision"],
                "identity": {"inputs_sha256": self.seen[str(path)], "receipt_sha256": mf.canonical(receipt),
                             "accepted": receipt["accepted"]}}

    def lane(self, job, module, evidence, revision):
        root = self.tree(evidence)
        if not root.is_dir():
            raise Refusal(f"lane evidence {evidence!r} is no directory")

        def unlisted(error):
            raise Refusal(f"lane evidence {evidence!r} holds a directory that cannot be listed: {error}") from error

        for directory, folders, files in os.walk(root, onerror=unlisted):
            for entry in (Path(directory, name) for name in (*folders, *files)):
                if entry.is_symlink() or not (entry.is_file() or entry.is_dir()):
                    raise Refusal(f"lane evidence {evidence!r} holds {str(entry.relative_to(root))!r}, a symbolic "
                                  "link or special file")
        data = self.read(root / "receipt.json", "lane receipt")
        receipt = parse(data, "lane receipt")
        cited = receipt.get("revision") if isinstance(receipt, dict) else None
        if not isinstance(cited, str):
            raise Refusal(f"the lane receipt of {evidence!r} is no object naming a revision")
        if cited != revision:
            return {"obligations": [], "refusals": [], "revision": cited, "receipt_sha256": self.seen[str(root /
                    "receipt.json")], "judge_sha256": None}
        return {**self.acc.lane(job, module, evidence, revision), "revision": cited}

    def hit_gate(self, path):
        data = self.read(path, "hit-gate campaign")
        sha = self.seen[str(path)]
        receipt = gate.judge(self.ctx["document"], self.ctx["acceptance_ctx"]["manifest_sha256"],
                             set(self.ctx["catalog"]), parse(data, "hit-gate campaign"), self.lane_module, sha)
        return {"receipt": receipt, "identity": {"campaign_sha256": sha, "receipt_sha256": mf.canonical(receipt)}}

    def manifest(self):
        """The hardware lane's check of the pinned manifest bytes and of its registry rows, made once."""
        if self.judged_manifest is None:
            data = self.ctx["files"]["hardware_profiles_sha256"]
            try:
                platforms, profiles = self.lane_module.check_manifest(parse(data, "hardware manifest"))
                self.lane_module.registry_rows(profiles)
            except self.lane_module.Stop as error:
                raise Refusal(f"the hardware lane refuses its manifest: {error}") from error
            self.judged_manifest = platforms, profiles, hashlib.sha256(data).hexdigest()
        return self.judged_manifest

    def fis(self, profile, files, revision):
        raw = self.read(files["episode"], "fault-injection receipt")
        receipt = parse(raw, "fault-injection receipt")
        episode = receipt.get("fis") if isinstance(receipt, dict) and receipt.get("envelope") == FIS_ENVELOPE else None
        if not (isinstance(episode, dict) and all(isinstance(episode.get(k), str)
                                                  for k in ("profile", "episode", "status", "verdict"))):
            raise Refusal(f"the fault-injection receipt is no {FIS_ENVELOPE} envelope with a text profile, episode, "
                          "status and verdict")
        if episode["profile"] != profile:
            raise Refusal(f"the episode receipt is profile {episode['profile']!r}, not {profile}")
        identity, pinned = {"episode_sha256": self.seen[str(files["episode"])]}, self.ctx["fis"]["profiles"][profile]
        if files["lane"] is None:
            if not failed_injection(episode):
                raise Refusal(f"the episode reads {episode['status']} {episode['verdict']} and names no lane receipt")
            return {"episode": episode, "lane": False, "identity": identity}
        lane = parse(self.read(files["lane"], "hardware lane receipt"), "hardware lane receipt")
        section = lane.get("hardware") if isinstance(lane, dict) else None
        if not (filled(episode["episode"]) and isinstance(section, dict)
                and section.get("episode") == episode["episode"]):
            named = section.get("episode") if isinstance(section, dict) else None
            raise Refusal(f"the lane receipt is episode {named!r}, not the fault-injection episode "
                          f"{episode['episode']!r}")
        role = (pinned["lane"]["profile"], pinned["lane"]["role"])
        if lane.get("envelope") != self.lane_module.ENVELOPE or (section.get("profile"), section.get("role")) != role:
            raise Refusal(f"the lane receipt is no hardware lane receipt of profile {role[0]} role {role[1]}")
        platforms, profiles, sha = self.manifest()
        timeouts = episode["timeouts"] if isinstance(episode.get("timeouts"), dict) else {}
        ran, digest = section.get("manifest_sha256"), mf.canonical(pinned)
        whole = hashlib.sha256(self.ctx["files"]["fis_profiles_sha256"]).hexdigest()
        drift = [*([f"the episode ran {episode.get('action')!r}, not the pinned profile's {pinned['action']!r}"]
                   if episode.get("action") != pinned["action"] else []),
                 *([f"the episode's test timeout is {timeouts.get('test_timeout_io_us')!r} us, not the pinned "
                    f"{pinned['timeout_io_us']}"] if timeouts.get("test_timeout_io_us") != pinned["timeout_io_us"]
                   else []),
                 *([f"the episode ran profile definition {episode['profile_sha256']}, not the pinned {digest}"]
                   if mf.digest(episode.get("profile_sha256")) and episode["profile_sha256"] != digest else []),
                 *([f"the episode ran under fault-injection manifest {episode['fis_profiles_sha256']}, not the pinned "
                    f"{whole}"] if mf.digest(episode.get("fis_profiles_sha256"))
                   and episode["fis_profiles_sha256"] != whole else []),
                 *([f"the lane receipt ran under manifest {ran}, not the pinned {sha}"]
                   if mf.digest(ran) and ran != sha else [])]
        _, reasons = self.lane_module.judge_profile(platforms, role[0], profiles[role[0]], [lane], sha, revision)
        return {"episode": episode, "lane": True, "revision": section.get("revision"), "reasons": reasons,
                "drift": drift, "lane_manifest": ran, "profile_sha256": digest, "fis_profiles_sha256": whole,
                "observed": lane_events(section),
                "identity": {**identity, "lane_sha256": self.seen[str(files["lane"])]}}

    def rehearsal(self, path):
        """The SHA-256 of the rehearsal record's bytes, which `runbook_grade` compares with the digest the committed
        index entry records. The bytes are hashed and left unparsed: the entry is the record's reviewed summary."""
        self.read(path, "rehearsal record")
        return {"record_sha256": self.seen[str(path)]}

    def gameday(self, path):
        """The parsed run record with the SHA-256 of its bytes and its date. `gameday_grade` reads its verdict after
        the record's bindings: for RERUN once `rerun` reproduces the record, and for any other package as its producer
        attests it."""
        run = parse(self.read(path, "game-day run record"), "game-day run record")
        if not isinstance(run, dict):
            raise Refusal("the game-day run record is no object")
        wrong = [k for k in RUN_TEXTS if run.get(k) is not None and not isinstance(run[k], str)]
        if wrong:
            raise Refusal(f"the game-day run record's {wrong} are not text")
        return {"record": run, "identity": {"record_sha256": self.seen[str(path)], "date": run.get("date")
                                            if dated(run.get("date")) else None}}


    def rerun(self, evidence):
        """`rerun` of `evidence` under the committed game-day catalog and fault-injection profiles, the directory
        recorded as a tree `--output` may not name."""
        if evidence is not None:
            self.tree(evidence)
        return rerun(evidence, self.ctx["gamedays"], self.ctx["fis"])


def guard_output(path, judges, *named):
    """Refuse an `--output` that does not resolve, that names a file of `named`, a pinned file, this script, an owning
    judge's script or a file `judges` recorded, or that lies inside a lane tree `judges` recorded: the write would
    change the evidence the receipt names. Refuse any other path at which an entry exists, so the run creates its
    receipt and replaces no file, whichever judge read it."""
    target = resolved(path, "--output")
    committed = (*(ROOT / file for file, _ in PINS.values()), __file__, *(HERE / name for name in OWNING))
    read = {Path(p).resolve() for p in (*named, *committed)} | judges.opened
    if target in read or any(target.is_relative_to(tree) for tree in judges.trees):
        raise Refusal(f"--output {path!r} names evidence this run read")
    if os.path.lexists(path):
        raise Refusal(f"--output {path!r} names an existing entry: the judge creates its receipt and replaces no file")


def acceptance_cited(acceptance):
    """The index of what the acceptance record cites, derived from that record: its source names and the catalog
    record and class package ids it cites, each the identity of a receipt whose home is the acceptance record."""
    sources = acceptance["sources"]
    records = {r for s in sources.values() for r in s.get("records", [])}
    packages = {c["package"] for c in acceptance["classes"].values() if c["package"] is not None}
    return set(sources), records | packages


def context(lane):
    """The acceptance record with its open gates and the index of what it cites (`acceptance_cited`), the Quint
    manifest's blocked cases, the cases of the END obligation (its tests and the tests of its controls), the open items
    of the hit-gate check over the committed hardware manifest, the obligation catalog, the pinned files' bytes (None
    for an absent file, whatever its pin), the repository root runbook files resolve against, the parsed
    fault-injection profiles and the game-day catalog (None when its file is absent), each judged from the bytes its
    digest names; `check` parses the runbook index and the alarm catalog from those bytes."""
    files = pinned_files()
    fis = parse(files["fis_profiles_sha256"], "fault-injection profiles")
    if not (isinstance(fis, dict) and isinstance(fis.get("profiles"), dict)
            and all(isinstance(p, dict) for p in fis["profiles"].values())):
        raise Refusal(f"{PINS['fis_profiles_sha256'][0]} holds no profiles map of profile objects")
    acceptance = parse(files["acceptance_sha256"], "acceptance record")
    manifest = files["hardware_profiles_sha256"]
    parse(manifest, "hardware manifest")
    args = argparse.Namespace(records=str(mf.RECORDS), manifest=str(gate.MANIFEST), obligations=str(gate.OBLIGATIONS))
    acc_ctx, log = acc.context(args, lane)
    if manifest is None or hashlib.sha256(manifest).hexdigest() != acc_ctx["manifest_sha256"]:
        raise Refusal(f"{PINS['hardware_profiles_sha256'][0]} changed while the check read it")
    quint_data = gate.read_file(acc.QUINT, "Quint manifest")
    if hashlib.sha256(quint_data).hexdigest() != acc_ctx["quint_sha256"]:
        raise Refusal(f"{acc.QUINT.relative_to(ROOT).as_posix()} changed while the check read it")
    quint = parse(quint_data, "Quint manifest")
    open_gates, _ = acc.check(acceptance, acc_ctx)
    end = acc_ctx["catalog"][END]
    gamedays = files["gamedays_sha256"]
    return {"acceptance": acceptance, "acceptance_gates": open_gates, "acceptance_cited": acceptance_cited(acceptance),
            "document": acc_ctx["document"], "hit_gate_open": gate.check(acc_ctx["document"], set(acc_ctx["catalog"])),
            "quint_blocked": quint["blocked"],
            "end_cases": [*end["tests"], *(control["test"] for control in end["controls"])], "files": files,
            "catalog": acc_ctx["catalog"], "root": ROOT, "fis": fis, "acceptance_ctx": acc_ctx, "log": log,
            "gamedays": parse(gamedays, "game-day catalog") if gamedays is not None else None}


def checkout_commit(lane):
    """The commit checked out in the tree this script runs from, or a Refusal when git cannot name it."""
    try:
        return lane.git_revision()
    except lane.Stop as error:
        raise Refusal(f"the checkout's commit cannot be read: {error}") from error


def drained(child):
    """The exit code of the started `child`, as `exit_code` reads it, and the bytes of its standard output and its
    standard error. The two pipes are read together, each as it has bytes ready, so a child that fills one pipe while
    the other is read goes on. Once the child has exited, the bytes the pipes hold are taken and the read ends, so a
    process the child left holding a pipe is not waited for."""
    pipes, code = (child.stdout, child.stderr), None
    held = {pipe: bytearray() for pipe in pipes}
    with selectors.DefaultSelector() as ready:
        for pipe in pipes:
            ready.register(pipe, selectors.EVENT_READ)
        while ready.get_map():
            if child.returncode is None:
                code = exit_code(child, os.WNOHANG)
            keys = ready.select(0.05 if child.returncode is None else 0)
            for key, _ in keys:
                if chunk := os.read(key.fd, 1 << 16):
                    held[key.fileobj] += chunk
                else:
                    ready.unregister(key.fileobj)
            if not keys and child.returncode is not None:
                break
    if child.returncode is None:
        code = exit_code(child)
    return (code, *(bytes(held[pipe]) for pipe in pipes))


def modified_files(root=ROOT):
    """The tracked files of the checkout at `root` that git does not show to hold their commit's bytes: each one that
    differs from the commit in the working tree or in the index, and each one an index flag (assume-unchanged or
    skip-worktree) leaves out of that comparison. Untracked files are left out. A Refusal when git cannot read the
    checkout or the exit status of a git child is lost. Git's two streams are read through pipes until git has exited
    (`drained`). A name is git's bytes for it turned to text by `os.fsdecode`, so a name that is no UTF-8 is listed,
    and git's standard error is decoded for a nonzero exit alone, with each byte off UTF-8 escaped."""
    def git(*args):
        try:
            with subprocess.Popen(["git", "--no-optional-locks", "-C", str(root), *args], stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE) as child:
                try:
                    code, printed, said = drained(child)
                except BaseException:
                    child.kill()
                    raise
        except OSError as error:
            raise Refusal(f"the checkout's state cannot be read: {error}") from error
        if code is None:
            raise Refusal(f"the checkout's state cannot be read: the exit status of git {args[0]} was lost")
        if code != 0:
            raise Refusal(f"the checkout's state cannot be read: git {args[0]} exited {code}: "
                          f"{said.decode('utf-8', 'backslashreplace').strip()}")
        return printed

    changed = {line[3:] for line in git("status", "--porcelain", "--untracked-files=no").splitlines()}
    # `ls-files -v` tags an entry H when git compares it and with another letter when a flag hides it.
    hidden = {entry[2:] for entry in git("ls-files", "-v", "-z").split(b"\0") if entry and entry[:1] != b"H"}
    return sorted(os.fsdecode(name) for name in changed | hidden)


def main(argv=None):
    parser = argparse.ArgumentParser(description="Check the failover readiness record, judge its evidence and "
                                     "write its pins.")
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ("check", "judge", "pin"):
        commands.add_parser(name).add_argument("--record", default=str(RECORD))
    commands.choices["judge"].add_argument("--inputs", required=True)
    commands.choices["judge"].add_argument("--output")
    commands.add_parser("digest").add_argument("runbook")
    args = parser.parse_args(argv)
    try:
        if args.command == "digest":
            sys.stdout.write(entry_digest(args.runbook, ROOT) + "\n")
            return 0
        if args.command == "pin":
            # `write_receipt` refuses a path that holds a `..` step or whose last component or the directory above
            # it is a link, so the record is read and replaced at the path its links and `..` steps resolve to.
            path = os.path.realpath(args.record)
            text, changed = pinned(gate.read_file(path, "readiness record", RECORD_LIMIT), pinned_files())
            if changed:
                gate.write_receipt(path, text)
            sys.stdout.write("".join(f"wrote pin {key}: {digest} of {PINS[key][0]}\n"
                                     for key, digest in changed.items()))
            return 0
        lane = gate.lane_module()
        data = gate.read_file(args.record, "readiness record", RECORD_LIMIT)
        record = parse(data, "readiness record")
        ctx = context(lane)
        if args.command == "check":
            report = check(record, ctx)
            rendered = json.dumps(report, indent=1) + "\n" + report["verdict"] + "\n"
            ready = True
        else:
            raw, judges = gate.read_file(args.inputs, "inputs file"), Judges(ctx, lane)
            inputs = parse(raw, "inputs file")
            # The record, the committed evidence and every script a judge loads are read from this tree, so the tree
            # is the revision's commit with each tracked file as committed. A revision off its shape is left to
            # `judge`, which refuses the inputs file.
            named = inputs.get("revision") if isinstance(inputs, dict) else None
            if isinstance(named, str) and mf.COMMIT.fullmatch(named):
                if named != (head := checkout_commit(lane)):
                    raise Refusal(f"the inputs name revision {named} and this checkout is at {head}: judge runs in "
                                  "a checkout of the revision it judges")
                if changed := modified_files():
                    raise Refusal(f"tracked files of this checkout differ from commit {head} or are hidden from "
                                  f"git's comparison: {changed}: judge reads the revision's own bytes")
            receipt = judge(record, inputs, ctx, judges, hashlib.sha256(data).hexdigest(),
                            hashlib.sha256(raw).hexdigest())
            rendered = json.dumps(receipt, indent=1, sort_keys=True, allow_nan=False) + "\n"
            ready = receipt["ready"]
            if args.output:
                guard_output(args.output, judges, args.record, args.inputs)
                gate.write_receipt(args.output, rendered)
                rendered = ""
    except FAULTS as error:
        print(f"readiness: refused: {error}", file=sys.stderr)
        return 2
    sys.stdout.write(rendered)
    return 0 if ready else 1


if __name__ == "__main__":
    sys.exit(main())
