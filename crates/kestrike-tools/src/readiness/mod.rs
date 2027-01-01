//! [`run`] serves the five commands of the failover readiness record. `check` validates the
//! record: the gates that keep failover closed, the pins of the files `check` reads, each failure
//! scenario's evidence by kind, the graded items and their floors, the wave plan and authority
//! roles, and the runbook index against the alarm catalog. `judge` grades supplied evidence against
//! the record to produce a readiness recommendation. `pin` writes the record's pins from the files
//! they name, `digest` prints the digest a rehearsal records for one runbook, and `decide` makes
//! the two decision files of a deploy wave from a receipt of `judge`, or refuses.
//!
//! # The record
//!
//! The record is `verification/readiness/failover.json` ([`RECORD`]). It holds:
//!
//! - `record`: `"failover-readiness"`, and `version`, an integer from 1 to 2^64 - 1.
//! - `pins`: one key per file of [`PINS`], each null or the SHA-256 of that file's bytes. The
//!   acceptance record and the two profile manifests are always pinned. The game-day catalog, the
//!   runbook index and the alarm catalog may have null pins; `check` skips the byte comparison for
//!   each null pin and adds an open item to the gate [`PINS`] names for the file, alongside the
//!   reasons the file's own rules report for that gate. A present optional file holds at most
//!   [`INPUT_LIMIT`] bytes. A change to a file whose pin is not null updates that pin in the same
//!   change; `pin` writes the new digest.
//! - `kinds`: the evidence kinds [`KINDS`], in order: the acceptance record's evidence kinds
//!   `model`, `simulation`, `hardware` and `store`, then `staging`, `rehearsal` and `review`.
//! - `gates`: the [`GATES`] in order, each `{owner, lifts_when, lifted}`. A lift is a reviewed diff
//!   of the record. A lift of a [`DEFERRED`] gate also needs a change to [`check()`] that replaces
//!   its standing reason with a rule judging the evidence. `budgets`, `authority`, `evidence-age`
//!   and the gates of the optional pins (`gamedays`, `runbooks` and `monitors`) lift once the rules
//!   of `check` list no reason for them. `judge` grades a lift of an optional pin's gate, and of
//!   `real-path`, against the gate's items (`LIFT_EVIDENCE`).
//! - `sources`: the record's own evidence sources, each `{kind, owner, evidence}`. A citation
//!   `source:item` names a source of this table and one receipt that source holds, or, as
//!   `gameday:<GD-n>`, a package of the game-day catalog; `check` reads the item as an identifier
//!   only.
//! - `classes`: one row per failure scenario: `meaning`, `failure_class` (FC1 to FC12 with a null
//!   `requirement`, or null with the `requirement` the row evidences: `R1` to `R12` of the plan, or
//!   `takeover R<n>` of the specification), `delegated` (null, `acceptance`, or the owners of a case
//!   they keep), `evidence` (kind -> citations `source:item`) and `excluded` (kind ->
//!   `{reason, owner}`). Each class row cites or excludes `staging`; a row's other kind that is
//!   neither cited nor excluded is open.
//! - `items`: one graded criterion each, in one of the [`DOMAINS`]: `id`, `domain`, `class` (a
//!   class row or null), `requirement` (its class row's requirement when that row names one),
//!   `criterion`, `kind`, `source`, `applicability`, `invalidators`, `max_age_days` (null until the
//!   lead of a ticket sets it in a reviewed change; what lifts the gate `evidence-age` stands in
//!   its `lifts_when`), `floor` (a [`FLOORS`] id or null) and `gap_owner`.
//!   `applicability` is `applicable`, or, for an item with a null or retention `floor`, an object
//!   with a reason under `not_applicable` and an `approver`, null until a reviewer of another model
//!   family than the author's approves. `invalidators` are labels of [`INVALIDATORS`], each
//!   naming the change that voids the item's evidence: `check` reads the labels as declarations,
//!   and `max_age_days` sets the age limit in days for evidence about state outside the
//!   repository. An applicable item of a class row has a `kind` outside that row's
//!   `excluded` map.
//! - An item's `source` is one of:
//!   - null, an open gap;
//!   - `review`, which a named reviewer grades;
//!   - `gate:<id>`, read from the gate's lift, a reviewed diff that `check` flags when repository
//!     evidence contradicts the lift; only the activation floor item named for one of
//!     [`ACTIVATION`]'s gates cites it, at the kind [`ACTIVATION`] gives;
//!   - `acceptance:<class>/<column>`, the acceptance judge's cell of a delegated class at that
//!     column and the item's kind, where the acceptance record cites evidence; a safety or
//!     retention floor item reads its own column, and a cold class claims no retention; a safety or
//!     retention floor item of a delegated class at an acceptance kind cites its own cell or is an
//!     open gap;
//!   - `record:<catalog id>`, a catalog record whose lane receipt grants the credit, at the kind
//!     [`JOB_KINDS`] gives the lane's job;
//!   - `runbook:<index id>`, of the kind `rehearsal`;
//!   - `runbooks`, for the item [`RUNBOOKS_ITEM`] of the kind `rehearsal`: `judge` grades it over
//!     the alarm catalog, `MISSING` while the catalog is absent, holds no row or holds a row whose
//!     runbook has no index entry, and otherwise as the worst of the entries its rows name, each
//!     aged by the item's `max_age_days`; a `VERIFIED` item holds the earliest of their rehearsal
//!     dates under `oldest_rehearsal`, which bounds the receipt's `valid_until`, and an item of
//!     another grade names, behind the worst entry's reason, each other runbook that keeps it
//!     down. A lift of the `runbooks` gate is contradicted while this item is unresolved. The item
//!     `operator-procedures` cites no source: its criterion speaks of every operator action, and
//!     the repository holds no inventory of them;
//!   - `gameday:<GD-n>`, of its package's [`MODE_KINDS`] kind;
//!   - `hit-gate` or `fis:<profile>`, of the kind `hardware`.
//!
//!   A review item's source is null, `review` or a `gate:` citation.
//! - `floors`: [`FLOORS`] id -> meaning: the floor classes of item that every exception leaves
//!   uncovered. A retention floor item may read not applicable where its scenario recovers no
//!   shard, with a reason the item's approver accepts; such an item holds an empty retained set,
//!   and a warm acceptance class's retention item reads applicable. The wave-halt and safety-alarms
//!   floors hold each item [`FLOOR_ITEMS`] names, at its kind, and may hold more.
//! - `waves`: `{unit: az-color, order, authorization}`, `authorization` holding the fields
//!   [`AUTHORIZATION`] names.
//! - `authority`: the [`ROLES`], each null or a role the owner names.
//! - `unmapped`: failure class id -> the reason no class row names it.
//!
//! # The runbook index and the alarm catalog
//!
//! The runbook index `docs/runbooks/failover/index.json` holds `index`, `version`, `sections` and
//! `entries`. `version` is the integer 2. `check` parses the index from the bytes its pin covers;
//! an absent file reads as an index with an empty `sections` and an empty `entries`. `sections`
//! lists, for a section of the runbook README, an object `{anchor, sources}`: `anchor` an anchor of
//! the README, each anchor once, or `""` for the whole README, and `sources` the production sources
//! that section cites, each `{path, symbol}`. Every line of the README that cites a
//! production source lies in a listed section that anchors that file, and `check` refuses a listed
//! source that its section does not cite. Each entry names one runbook by its `id`, a slug (`SLUG`:
//! a letter or digit, then letters, digits, `-` and `_`), and holds `file`, the runbook, a UTF-8
//! file of at most [`INPUT_LIMIT`] bytes under `docs/runbooks/failover/` named by its own resolved
//! path, `kind` (procedure or investigation), `actions`, `alarms`, `status` ([`STATUSES`]),
//! `verified_sha256`, `verified_revision`, `rungs`, `paths`, `limitations` and `rehearsal`. Each
//! action is `{path, symbol, sha256}`. `path` is repository-relative and resolves as production
//! code in a Rust source file whose bytes are UTF-8, and `sha256` holds the SHA-256 of
//! that source's bytes once rehearsed, null on a DRAFT entry. `rehearsal` is null or
//! `{record_sha256, executor, author, date, result}`, with a `result` of [`RESULTS`]. `check`
//! refuses an entry whose runbook holds, in the `Status` row of its header table
//! ([`stated_status`]), a cell that is, whole and as plain text, a word of [`STATUSES`] other than
//! the entry's `status`. A cell of any other text, a status word inside marks among them, is not
//! compared, so keeping the page and the entry equal stays the author's.
//!
//! Each alarm catalog `runbook` slug needs an entry, and the `alarms` of an entry that no row names
//! is empty, for paging and ticket rows alike. `executor` and `author` are opaque handles copied
//! from the rehearsal record, which stays outside the repository under `record_sha256`; `check`
//! compares the handles from the index alone. VERIFIED needs a MET rehearsal and an empty
//! `limitations`, VERIFIED WITH LIMITATIONS a MET one and its limitations; either needs the
//! tabletop rung, at least one path, a verified digest and revision, and each action's `sha256`.
//!
//! The README's rung rule ([`live_rungs`]) holds an entry to the isolated-live or game-day rung:
//!
//! - when a paging row names it;
//! - when the guide that row names reaches the entry's file for the alarm ([`routed`]): a line of
//!   the guide that holds the alarm's id holds the file's name, each whole or split by plain
//!   markup; a line that holds the id holds a bracket outside a plain inline link while the guide
//!   names the file anywhere; or the guide is outside plain text, and then reaches every procedure;
//! - when the entry's file names IRREVERSIBLE or HIGH-BLAST-RADIUS on any line, whole or split by
//!   plain markup (`RISKY`);
//! - when its header states no mild effect ([`stated_effect`]: the README's header table under the
//!   title, its rows [`HEADER_ROWS`] in order, with a READ-ONLY or REVERSIBLE cell in plain text);
//! - or when it states one over text that `check` reads only in part ([`plainly`]): outside fenced
//!   blocks and code spans, a tag other than one closed anchor that leads its line, or a link other
//!   than `[text](destination)` with a plain destination; on any line, a comment opener or a run of
//!   three backticks or tildes off the first column; a character outside ASCII.
//!
//! A code span is one that `check` pairs on one line ([`unspanned`]): on a line that keeps a
//! backtick outside those spans or opens one inside a link, a tag, a web address or a footnote's
//! label, and on each line after it up to a blank line or a fenced block, every `<` and every link
//! of another form counts as outside a code span. The rung rule holds every form that `check` reads
//! only in part. An entry the rule holds that is neither DRAFT nor STALE and lists neither live
//! rung is an open item of the `runbooks` gate.
//!
//! `paths` lists the file's anchors the rehearsal exercised, each a heading slug or an explicit
//! anchor of the file ([`anchors`]). `check` refuses an entry that reads VERIFIED while its `paths`
//! leave out the anchor of a step heading of its file, and holds such an entry over a page with a
//! line that looks like a step heading and is none the rule counts; "Recording a rehearsal" of
//! the README states both forms. An entry that reads VERIFIED WITH LIMITATIONS may leave steps
//! out. The rule runs on an entry with no stale reason: a step added after the rehearsal reads
//! the entry STALE. A PARTIAL, NOT_MET or INVALID rehearsal stays on a DRAFT
//! entry. `check` validates only the commit format of `verified_revision`: that the recorded
//! digests' bytes are the ones the rehearsal met at that commit is the recorder's comparison, which
//! the README orders ahead of the commit that holds the entry and neither `check` nor `judge`
//! proves. One file may serve
//! several slugs, one entry each, and entries that share a file carry equal [`SHARED`] fields: one
//! list of actions, one verification and one rehearsal.
//!
//! `verified_sha256` is the digest of the runbook and what it cites as the tree held them when the
//! entry was recorded ([`rested_digest`]): the SHA-256 of
//! the runbook's bytes when the runbook names no README.md; otherwise the SHA-256 of the 32-byte
//! SHA-256 digests of the runbook's bytes and of each section of
//! `docs/runbooks/failover/README.md` it cites, in the README's order ([`cited_anchors`],
//! [`cited_sections`]); and where those sections cite sources, the SHA-256 of that digest followed
//! by each cited source's path and its anchor and symbol pairs, with a NUL behind each field, then
//! its digest's bytes. A link such as `README.md#anchor` with an anchor that [`cited_anchors`]
//! recognizes cites that section, and an explicit anchor directly above a heading names that
//! heading's section. A mention or link of the README with no recognized anchor, or one whose
//! anchor [`decoded`] changes, cites the whole README, and each fragment of such a mention names an
//! anchor the README holds: for a fragment the README lacks, `digest` refuses the runbook and a
//! rehearsed entry reads STALE.
//!
//! While the README holds a block, a tag or a heading that the scan reads otherwise than the
//! rendered page ([`sectioned`]), no link to one of its anchors resolves. Such a form is a comment
//! opener or a fence run anywhere but at a line's first column, an HTML tag outside a code span
//! other than a closed anchor that leads its line, a `<` on a line whose code spans `check` cannot
//! tell ([`unspanned`]), a `<` behind the end of a comment block on its line, a heading with
//! markup, an underlined heading, or a heading behind a quote marker, a list marker or four
//! columns.
//!
//! A byte change of the file, of a README section it links, of a source such a section cites (the
//! digest's input holds each such source's SHA-256 at the recording) or of an action's source
//! after its digest was recorded reads STALE, as does a linked README anchor that the README no
//! longer holds. Where the README stays one that [`sectioned`] reads and every cited anchor still
//! resolves to the same section, an edit confined to a README section outside every rehearsed
//! runbook's citations leaves every entry's status as it is. A heading of an earlier section
//! renamed to a cited section's title takes that slug and moves the cited heading to a suffixed
//! slug, and the entry then reads STALE.
//!
//! The alarm catalog holds `rows`, each row carrying `id`, `severity` (page or ticket), `runbook`
//! (a `SLUG`, the id of its runbook's index entry) and, when stated, `basis` (an object from each
//! number of the row to the label of its basis, or null). An entry's `alarms` are exactly the rows
//! whose `runbook` is its id. `check` refuses a paging row whose `runbook` names no index entry,
//! and a ticket row whose `runbook` names none is an open item of the `runbooks` gate.
//!
//! # The game-day catalog
//!
//! The game-day catalog `verification/readiness/gamedays.json` holds `catalog`, `version`,
//! `run_rule`, `budgets` and `entries`. `run_rule` is the text every run obeys. Its budgets are
//! [`BUDGETS`] in order with the units it fixes, each `{unit, meaning, value}`, the value null
//! until the lead of a ticket sets it in a reviewed change; what lifts the gate `budgets` stands in
//! its `lifts_when`. The entries are GD-1 to GD-14 in order, each with:
//!
//! - `id`, and `mode`, the one [`GAMEDAY_MODES`] fixes; [`MODE_KINDS`] maps it to the kind it
//!   produces: a causal or rehearsal package runs in staging and grades staging items, a tabletop
//!   grades rehearsal items;
//! - `class`, the class row of its items, or null when its items name no class;
//! - `claim` and `not_claimed`;
//! - `hypothesis`, clauses of `{clause, bound, items}`: a bound naming a budget or null, and the
//!   package's items the clause grades; together the clauses cover every item of the package, and
//!   [`GAMEDAY_BOUNDS`] fixes which budget bounds which item of each package;
//! - `injection`, `{action, profile}`: the profile a name of `scripts/fis-profiles.json` whose
//!   action [`GAMEDAY_ACTIONS`] fixes for the package, or null for a package without an action in
//!   [`GAMEDAY_ACTIONS`];
//! - `oracle`, `{reach, expected}`: how the run shows it reached its intended fault, and the
//!   outcome it records;
//! - `guardrail`, the abort conditions;
//! - `restoration`, `{class, steps}`: `automatic` when the system returns to its prior state
//!   without an operator, `persistent-manual` when an operator step restores it, and `destructive`
//!   when the run changes state irreversibly; a tabletop sets its profile to null and restores
//!   `automatic`, and a package of [`HOST_STOPS`] restores `persistent-manual` or `destructive`;
//! - `prerequisites`, as many distinct texts as [`GAMEDAY_PREREQUISITES`] counts: a missing one
//!   carries `TBD - BLOCKS EXECUTION` and a met one keeps its text alone;
//!   a prerequisite names the environment or a capability the runbooks mark blocked, and the
//!   runbook states the access each of its steps requires;
//! - `runbooks`, index ids, and `items`, the items whose source names the package;
//! - `judge`, the receipt's key of the owning judge whose rules re-derive the package's result from
//!   its run records, or null where no owning judge re-derives it; the command `judge` reruns those
//!   rules over a run's evidence. The field equals the key [`GAMEDAY_JUDGES`] fixes for the
//!   package, and [`GAMEDAY_JUDGES`] names a package exactly where [`CONFIRMS`] holds the function
//!   that confirms its run record by that rerun.
//!
//! A run record reads VERIFIED only through its package's function in [`CONFIRMS`], so a package
//! with a null `judge` grades its run record at most UNVERIFIED, marked `unjudged`. A clause with a
//! bound grades only items off the floors, so a missed budget is a gap an exception may cover, and
//! each class row graded here whose applicable kinds include simulation and at least one other kind
//! holds its simulation safety item on the safety floor. [`GAMEDAY_SAFETY`] fixes the items of each
//! package that stay on the safety floor, so a
//! staged safety failure stays outside every exception. Each item of a package carries the
//! `guardrail` invalidator and, where the package names a profile, the `manifest` one. Each item of
//! a tabletop carries the `runbook` invalidator, since the tabletop walks a runbook; so does each
//! item of a rehearsal that lists a runbook, since its run carries out that runbook's
//! procedure and a changed step changes what the run must show; and so does each item of a package
//! whose oracle's `expected` names the runbook index ([`RUNBOOK_INDEX`]), since a runbook's new
//! revision voids the link its run observed. A causal package injects a fault and states its
//! expected outcome in its own entry; the runbooks it lists supply the reads, waits and approvals
//! its prerequisites name, and its items need the `runbook` invalidator only where its oracle's
//! `expected` names [`RUNBOOK_INDEX`]. The package's digest covers its entry, and the `runbook`
//! invalidator declares a change of a runbook or of the index.
//!
//! A package's digest is [`crate::measurement_frame::canonical`] of its entry without its `judge`,
//! the run rule, the budgets its clauses name and, when it names a profile, the profile's row with
//! the manifest fields the controller reads for it, so a change to one of them stales only the run
//! records of the packages that read it. A row cites a package as `gameday:<GD-n>` under its mode's
//! kind, only a package that grades one of the row's items, and every class a package grades cites
//! it so. Run records stay outside the repository.
//!
//! # The rules of `check`
//!
//! The record holds at most [`RECORD_LIMIT`] bytes, and `check` refuses a larger file before it
//! reads any of them. Class and source names are lowercase words joined by hyphens, every text
//! field contains at least one non-whitespace character, and citations contain only non-whitespace
//! characters. A row delegated to `acceptance` names the failure class
//! [`DELEGATED_FAILURE_CLASSES`] binds its acceptance class to, and cites `acceptance:<class>`
//! under each of the acceptance record's four evidence kinds, its unrun kinds included; it defers
//! each of those cells to the acceptance record's verdict. Its `staging` cell holds a written
//! exclusion, and its `rehearsal` and `review` cells hold no citation and read excluded or open.
//! [`DELEGATED_FAILURE_CLASSES`] holds one entry per acceptance class; `check` binds only those
//! rows' failure classes, and every other row's failure class or requirement is a label the
//! reviewed record sets.
//!
//! `check` builds the committed context with [`crate::acceptance::context`] over the committed
//! acceptance record, hardware manifest, obligation catalog, measurement records, Quint manifest
//! and sizing worksheet, and runs [`crate::acceptance::check`] over them. The context's measurement
//! frame resolves source anchors: it builds its source lister with Cargo and starts it, refuses an
//! anchor on a Python source, and starts Git to list the tracked
//! files, so `check` needs the Rust toolchain and Git. `check` reads the always-pinned
//! files before that context, judges the acceptance record and the hardware manifest from the bytes
//! it compares with their pins and the Quint manifest from the bytes the acceptance context hashed,
//! and refuses a repeated object key in the record, the acceptance record, the hardware manifest or
//! the Quint manifest. The real-path gate's reasons are the open items [`crate::hit_gate::check`]
//! lists for the hardware manifest, plus the platform row rule.
//!
//! `check` accepts a record only where each of these rules holds, and otherwise refuses it with
//! exit 2:
//!
//! - The keys of [`DELEGATED_FAILURE_CLASSES`] equal the acceptance record's classes.
//! - The record fits within [`RECORD_LIMIT`] bytes and holds exactly the keys [`KEYS`]; its kind is
//!   `"failover-readiness"` and its version an integer from 1 to 2^64 - 1.
//! - The pin keys are exactly [`PINS`]; each pin that is not null names a present file and equals
//!   the SHA-256 of its bytes, and each always-pinned file has a pin that is not null. The kinds
//!   are [`KINDS`].
//! - The gate ids are [`GATES`] in that order; each gate holds exactly [`GATE_KEYS`], an `owner`
//!   and a `lifts_when` that each hold a non-whitespace character, and a boolean `lifted`; the
//!   repository's evidence is consistent with each gate marked `lifted` ([`contradictions`]).
//! - Each source holds exactly `kind`, `owner` and `evidence`, with a kind of [`KINDS`] and a name
//!   outside `acceptance`, `gameday` and the acceptance record's source names, and at least one row
//!   cites it.
//! - Each class row holds exactly [`CLASS_KEYS`] and a meaning, with a failure class and a null
//!   requirement or a null failure class and a requirement. Each citation list holds one or more
//!   distinct entries.
//! - Each citation has the form `source:item`; a delegated row's citations name `acceptance`, a
//!   citation `gameday:<GD-n>` names a package of the game-day catalog whose mode's kind in
//!   [`MODE_KINDS`] is the kind the citation stands under, and every other citation names a source
//!   of the `sources` table whose declared kind matches the kind the citation stands under.
//! - A citation names an item outside the catalog records and package ids the acceptance record
//!   cites, since one receipt has one home.
//! - Only an acceptance class delegates to `acceptance`, and every acceptance class does.
//! - A row delegated to named owners cites nothing and excludes every kind. A row that is not
//!   delegated and names a failure class leaves a kind unexcluded, and so does at least one row of
//!   each failure class. Citing a kind and excluding it are mutually exclusive.
//! - For each failure class from FC1 through FC12, a row names the class or an `unmapped` entry
//!   explains it, and one of the two alone.
//! - Each item has the shape of the `items` row, a criterion, a kind its class row leaves
//!   unexcluded, and a source that follows the source grammar of the `items` row and names a
//!   catalog record outside those the acceptance record cites. Every domain holds an item.
//! - The floors are exactly [`FLOORS`], each with an item. The activation floor holds exactly the
//!   items of [`ACTIVATION`]'s gates, and the wave-halt and safety-alarms floors hold each item
//!   [`FLOOR_ITEMS`] names, at its kind. Of the acceptance classes, the warm ones alone hold
//!   retention floor items, and a warm acceptance class's retention floor item reads applicable.
//!   Each class row, apart from one delegated to named owners or excluding every kind, holds a
//!   safety item and, when warm, a retention item, at most one of each per kind; the rule counts
//!   the items that name the row's class.
//! - `waves` holds the unit, order and authorization fields, and each role of `authority` is null
//!   or a text.
//! - Every object in the runbook index, the alarm catalog and the fault-injection profile table has
//!   distinct keys. Each optional pinned file, runbook file and action source holds at most
//!   [`INPUT_LIMIT`] bytes. Each runbook id of an alarm row or an index entry is a `SLUG`.
//! - Each index entry's file is a UTF-8 file under `docs/runbooks/failover/` named in its own
//!   spelling. An action's path is its source's repository-relative spelling, and a DRAFT entry's
//!   actions hold null digests. `check` refuses an action anchor that does not resolve with a
//!   sentence that names the runbook STALE, the anchor's path and its symbol, and an action source
//!   whose bytes are no UTF-8 with a sentence that names the runbook STALE and the source's path.
//! - Each rehearsal path names an anchor of the file. An entry's alarms are the present catalog's
//!   rows that link it, and each paging row's runbook names an index entry. An entry other than
//!   DRAFT holds the rehearsal, rungs, paths, digests and revision its status needs, and its
//!   rehearsal's executor differs from its author, compared with case and surrounding space set
//!   aside. Entries of one file hold equal [`SHARED`] fields.
//! - Each class row holds a staging citation or a written staging exclusion. A row cites a package
//!   only where the package grades one of the row's items, and cites a package id only under the
//!   source `gameday`, a name reserved for the game-day catalog. The fault-injection manifest holds
//!   its `profiles` and eligible-types maps.
//! - The game-day catalog holds the budgets and units of [`BUDGETS`], the modes [`GAMEDAY_MODES`]
//!   fixes and the budget bindings [`GAMEDAY_BOUNDS`] fixes; each profile's action is the one
//!   [`GAMEDAY_ACTIONS`] fixes and an eligible one, and each package's prerequisites are as many
//!   distinct texts as [`GAMEDAY_PREREQUISITES`] counts.
//! - Each package grades an item; its clauses' items cover its items; its items are the items that
//!   cite it; its class is one of its items' classes; and its graded class cites it under a cell of
//!   its kind. A bounded clause grades only items off the floors, and each package's safety floor
//!   items are the ones [`GAMEDAY_SAFETY`] fixes.
//! - A tabletop holds a null profile, the restoration `automatic` and items off the floors, each
//!   item with the `runbook` invalidator. Each item of a rehearsal that lists a runbook, and of a
//!   package whose oracle reads the runbook index, carries the `runbook` invalidator; each package
//!   item carries `guardrail` and, where its package names a profile, `manifest`.
//! - A package of [`HOST_STOPS`], one that stops or restarts hosts, a partition or an AZ, holds the
//!   guardrails of [`HOST_GUARD`] and a restoration other than `automatic`.
//!
//! # The report of `check`
//!
//! On a record that passes, `check` prints a JSON report as one document, whose `verdict` member
//! reads NOT READY, and exits 0. The report holds:
//!
//! - `gates`, every gate that reads `lifted: false`, in record order;
//! - `open`, each gate whose lift `check` contradicts, with the contradictions a lift would meet,
//!   and each gate that carries [`STANDING`]'s note; a gate absent from `open` stays open while it
//!   reads `lifted: false`, and its lift is a reviewed diff that `check` holds no evidence against;
//! - `failure_classes`, each failure class FC1 to FC12 with the rows that name it, and `unmapped`,
//!   the record's reasons;
//! - per row its failure class, its requirement, its delegate, its open kinds, its excluded kinds
//!   and, for a row delegated to `acceptance`, the evidence kinds that the acceptance record lists
//!   unrun for the row's class;
//! - the items per domain and per floor, each not-applicable item with its reason and approver, and
//!   `gaps`, each applicable item with a null source and its gap owner; a source names where an
//!   item's grade is read, and `check` reads the source alone, so an item with a source may still
//!   hold no evidence;
//! - each index entry's status, STALE when its file's bytes and the README sections it links differ
//!   from `verified_sha256`;
//! - the alarm cross-check, `skipped` while the alarm catalog is absent.
//!
//! The open items of each gate are:
//!
//! - `evidence-age`: each item with a null `max_age_days`, which reads POLICY UNDEFINED;
//! - `authority`: each null role, launch and risk naming one role, and each not-applicable item
//!   with a null approver;
//! - `runbooks`: each DRAFT, STALE or VERIFIED WITH LIMITATIONS entry (with its limitations), each
//!   entry the rung rule holds without a live rung and each ticket row without an entry, and an
//!   index with an empty `entries`, an absent alarm catalog, a present one with a null pin and one
//!   with an empty `rows`;
//! - `gamedays`: each package's TBD prerequisites, null budgets and a tabletop's empty `runbooks`,
//!   which block the package; the report lists each package's mode, kind, digest and blockers;
//! - `budgets`: each null budget, a null game-day catalog pin and an absent catalog;
//! - `monitors`: the rows with the label `assumed` under any number, the rows with an absent, null
//!   or empty basis, and an alarm catalog with an empty `rows`.
//!
//! While `monitors`, `runbooks` or `gamedays` is unlifted and its file pinned, the report adds the
//! gate's reason from [`STANDING`] under `open`. The reason names what `check` reviews in the
//! gate's file and what it leaves to `judge`. It is advisory: `judge` grades a lift of any of the
//! three gates against its items (`LIFT_EVIDENCE`). `unrun` lists whole kinds; `acceptance check`
//! prints the gaps within a cited kind.
//!
//! A pass shows that the record is well formed, agrees with its pins and lifts only gates that the
//! committed acceptance record, Quint manifest, obligation catalog, hardware manifest, pins, item
//! table, authority roles, runbook index, alarm catalog and game-day catalog leave uncontradicted.
//! `check` reviews only the shape and links of those files, so a pass leaves open whether the
//! evidence is fresh, an alarm reaches its route, a rehearsal happened, a game day ran and a wave
//! is authorized. Every pass prints NOT READY, because a verdict needs the evidence receipts that
//! `judge` alone reads.
//!
//! # `pin`
//!
//! `pin` writes the pins `check` compares. It reads the record and the files [`PINS`] names, and
//! replaces the text of each pin's value that is not null and differs from the SHA-256 of its
//! file's bytes with that digest ([`pinned`] over [`pin_digests`], which supplies `check` with the
//! expected digests). Every other byte of the record stays as it was, key order and layout
//! included, and a record whose pins already agree stays unwritten. A null pin stays null whether
//! or not its file exists: pinning an optional file is a reviewed line of the record.
//!
//! `pin` runs only the pin rules of `check`, in the calling process.
//! `bash scripts/tool.sh readiness pin` builds the tool first, so it needs the pinned Rust
//! toolchain. `pin` prints one line per pin it wrote, `wrote pin <key>: <digest> of <path>`, in the
//! order of [`PINS`], and exits 0; each pin that is not null then equals its file's digest. The
//! files' contents and the record's other rules stay for `check` to judge.
//!
//! `pin` exits 2, with the record as it was and an empty standard output, for a record that is
//! unreadable, over [`RECORD_LIMIT`] bytes, invalid JSON or holds a duplicate object key; for a
//! record that holds a byte outside ASCII; for pin keys other than [`PINS`]; for a null pin of an
//! always-pinned file; for an always-pinned file that is absent or unreadable; for a pin that is
//! not null and names an absent optional file, since the change that removes the file also unpins
//! it; for an optional file that is a link, no regular file or over [`INPUT_LIMIT`] bytes; and for
//! a write failure, where `pin` reports the error from [`crate::hit_gate::write_receipt`],
//! including a record longer than the soft file size limit. That function replaces the record, at
//! the path its links and `..` steps resolve to, by a synced sibling file renamed over it.
//!
//! # `judge`
//!
//! `judge` reads the record and builds the committed context as `check` does, reads and parses an
//! inputs file of the keys [`INPUT_KEYS`] and holds the checkout to its `revision`, then runs the
//! rules of `check` before checking the inputs' fields. `judge` needs the Rust toolchain and
//! Git too:
//!
//! - `revision`, the 40-hex release revision that acceptance, lane, hit-gate, fault-injection and
//!   game-day evidence must name, and `date`, the judging day (YYYY-MM-DD), which aging and
//!   exception expiry read. `judge` reads the record, the pinned files, the committed evidence
//!   and the sources the rerun builds from the tree it runs
//!   in, so it runs in a git checkout of `revision`. It refuses, with exit 2, a checkout at another
//!   commit ([`checkout_commit`]), one holding a tracked file that differs from that commit in the
//!   working tree or the index or that an index flag (assume-unchanged, skip-worktree) hides from
//!   git's comparison ([`modified_files`]), and one git cannot read. The tree state is the one
//!   `git status` and `git ls-files -v` report at the time of the check; `judge` admits untracked
//!   files (the inputs, the evidence, the receipt). With an explicit `--record`, `judge` grades the
//!   bytes it reads and identifies those bytes by `record_sha256`.
//! - `acceptance`, an inputs file that [`crate::acceptance::judge`] grades read-only; the
//!   acceptance record's classes carry their lane, package and comparison evidence, so this file is
//!   the one input that supplies them, recovery package campaigns included. A lane evidence path
//!   and a package, comparison or sizing file it names resolve as a `lanes` path does, and `judge`
//!   refuses the `acceptance` inputs file where any such path fails to resolve.
//! - `lanes`, `[{job, module, evidence}]`. `judge` credits an entry whose receipt names the judged
//!   revision by invoking the running image once as `verify-receipts` with command
//!   `credit`, `--receipt` and `--read-only`, through
//!   [`crate::acceptance::LaneAdapter::lane`] under [`crate::acceptance::LANE_TIMEOUT`]. The
//!   readiness adapter refuses a path that does not resolve (a symbolic link loop), and its walk
//!   of the entry's tree refuses a link and a special file, each ahead of the revision check. A
//!   lane receipt naming another revision reads STALE at that check, ahead of
//!   [`crate::hit_gate::plain_tree`] and of `credit`. For a receipt of the judged revision,
//!   `plain_tree` refuses a link, a special file, a
//!   file over [`crate::hit_gate::READ_LIMIT`] bytes, and more entries or depth than
//!   [`crate::hit_gate::TREE_ENTRIES`] and [`crate::hit_gate::TREE_DEPTH`] before `judge` runs
//!   `credit`.
//! - `hit_gate`, a hit-gate campaign that [`crate::hit_gate::judge`] grades; its candidate is the
//!   revision.
//! - `fis`, `{profile: {episode, lane}}`: a fault-injection episode receipt in the controller's
//!   version 1 envelope ([`FIS_ENVELOPE`]), whose profile and episode id `judge` checks, and the
//!   hardware lane receipt of that episode, which [`crate::hardware_lane::judge_profile`]
//!   re-validates at the revision under the pinned manifest; the lane receipt must carry the
//!   hardware lane's envelope and the pinned profile's lane profile and role. `lane` is null only
//!   for an episode that failed to inject or reads INVALID before a launch. At the first judgment
//!   that reaches the manifest, `judge` checks the manifest's registry rows; `judge` refuses the
//!   episode where the check refuses the
//!   manifest, and a failed check produces a `Fault` refusal in the receipt. `judge` keeps a
//!   manifest the check admits. After a refusal or fault of that check, the next judgment that
//!   reaches the manifest runs the check again.
//! - `gamedays`, `[{id, package_sha256, catalog_sha256, record}]`: a run record kept outside the
//!   repository. The record holds `id`, `mode`, `revision`, `run_status`, `verdict`,
//!   `package_sha256` and `catalog_sha256` (equal to the inputs entry's, the latter the package
//!   digest `check` reports), optional per-item `objectives` (item -> MET, NOT_MET or INVALID) and
//!   `date`, and for a tabletop `executor`, who walked it, and `author`, who wrote it, two attested
//!   names that `judge` compares as text. The entry of GD-2, the one package the tool
//!   `gameday-judge` judges, also holds [`RERUN_KEYS`]: `seal_sha256`, the SHA-256 of the evidence
//!   directory's seal `injection/collected.json` as the stop controller printed it, and
//!   `evidence`, that directory or null; `judge` refuses an `--output` inside that directory. The
//!   inputs file pins the seal apart from the directory, so a directory sealed again after its
//!   collection changed no longer matches the pin.
//!
//!   For GD-2 `judge` first runs [`rerun`]: in a scratch directory `readiness-rerun-*` of mode
//!   0700 under the checkout's `target` it writes the committed catalog and profiles, and it starts
//!   `bash scripts/tool.sh --fresh-build <scratch>/build gameday-judge` with `--evidence`,
//!   `--record`, `--catalog`, `--profiles` and `--identity`, the null device as standard input and
//!   the caller's variables less `BASH_ENV` and `SHELLOPTS`. The launcher builds the tool there
//!   from the checkout's sources for this rerun alone, the child writes its record there, and
//!   `rerun` attempts to remove the scratch directory before every return once it stands; a failed
//!   removal replaces the rerun's result with a fault. The one wait on the
//!   child has no deadline, and a signal that ends the process during that wait leaves the scratch
//!   directory.
//!
//!   After the rerun, `judge` grades binding mismatches before checking the seal: another mode
//!   or id reads MISSING, another catalog definition or revision STALE, and another filled package
//!   UNVERIFIED. Once the bindings pass, `judge` refuses a record whose
//!   `seal.sha256` differs from the pin, the
//!   evidence when the rerun's seal differs from the pin, and a record whose keys or values differ
//!   from the rerun's record ([`judged_record`]), naming the stated and the
//!   rerun's `run_status` and `verdict`. Either seal refusal reads MISSING; a record that differs
//!   from the rerun's reads FAILED when the rerun reads DISPROVEN and MISSING otherwise. A null or
//!   absent `evidence`, an ignored SIGCHLD, a directory the game-day judge refuses (its refusal
//!   passed on, a wrong-shaped directory or a file over its size limit among them), or a rerun
//!   whose exit contradicts its record's verdict leaves the record unconfirmed: a grade it would
//!   read VERIFIED reads UNVERIFIED with that reason.
//!
//!   For every other package the record's `verdict` and `objectives` are its producer's
//!   attestation: `judge` checks the record's bindings and reads the outcome as stated, and since
//!   the producer alone attests to the outcome, `judge` reports an otherwise VERIFIED grade as
//!   UNVERIFIED marked `unjudged` (see the catalog's `judge`). One record per package: the receipt
//!   covers the runs supplied, and the owner reads any earlier attempt apart.
//! - `runbooks`, `{index id: rehearsal record file}`, each id an index entry that records a
//!   rehearsal. `judge` hashes the file's bytes and refuses, naming the entry, a file it cannot
//!   read and one whose SHA-256 is not the `record_sha256` the committed entry records, so
//!   the operator holds the record the reviewed index names. The index entry supplies the record's
//!   reviewed result, paths, executor and author. A runbook item binds by bytes: the runbook file's
//!   digest and each action source's digest, which `check` compares on every run, and this
//!   record's digest. The entry's `verified_revision` names the commit the rehearsal ran against,
//!   an earlier commit than any that holds the entry, so `judge` binds the item by those digests
//!   alone.
//! - `reviews`, `[{item, reviewer, revision, date, artifact_sha256, grade, reason}]` for items
//!   whose source is `review`, with a named reviewer and reason, the 40-hex release revision the
//!   reviewer graded and a grade of [`REVIEW_GRADES`]. `artifact_sha256` is the reviewer's handle
//!   for an artifact kept outside the repository: `judge` checks its SHA-256 shape and copies it
//!   into the receipt, where the wave's authorizer reads the artifact behind it.
//! - `exceptions`, `[{item, reason, risk_owner, approver, expiry, compensating_control}]`.
//!
//! ## Grades
//!
//! `judge` requires distinct object keys in the record, the inputs file and each file it decodes by
//! [`crate::recovery_packages::parse`]; the committed acceptance context and the files the
//! acceptance inputs file or a hit-gate campaign names follow their owning judges' readers. Each
//! item reads one of
//! [`GRADES`]. An item that is not applicable reads NOT APPLICABLE once its approver is set,
//! MISSING before. Otherwise its source decides. A game-day run record, a fault-injection episode
//! and a lane receipt pass binding checks before `judge` reads their verdicts, and `judge` checks a
//! GD-2 run record against its pinned seal and the game-day judge's rerun after its bindings (see
//! `gamedays`); an index entry's DRAFT or STALE status decides before its supplied record.
//!
//! The grades then fall in this order:
//!
//! - A null source, an absent input or an absent reviewer entry reads MISSING. Evidence naming no
//!   revision, evidence its owning judge refuses or a record of another filled package reads
//!   UNVERIFIED. `judge` refuses a run record with a mismatched game-day package id or mode and
//!   grades it MISSING.
//!   Evidence bound to another revision, package definition, fault-injection action, test timeout,
//!   profile digest or manifest file, hardware manifest, rehearsal record or runbook bytes reads
//!   STALE.
//! - Then INVALID or FAILED_TO_INJECT reads MISSING. A fail, DISPROVEN or NOT_MET reads FAILED,
//!   also from a halted run or a tabletop without an independent executor, as does the
//!   preservation floor item `suffix-damage` while a hit-gate receipt at the revision hands
//!   preservation off.
//! - INCONCLUSIVE, a run other than COMPLETED, a tabletop without an executor apart from its
//!   author, a demoted acceptance column, a DRAFT runbook or one VERIFIED WITH LIMITATIONS, which
//!   names them, reads UNVERIFIED.
//! - A pass, HELD of a causal run or episode or MET of a rehearsal or tabletop reads VERIFIED, and
//!   a verdict outside its mode's words UNVERIFIED.
//!
//! A missing [`CONFIRMS`] entry marks a package whose catalog entry leaves the owning judge null.
//! Where aging leaves a run record of such a package VERIFIED, `judge` grades it UNVERIFIED, marks
//! it `unjudged`, and forms the reason by appending `unjudged` to the producer's verdict; every
//! other grade stands.
//!
//! A fault-injection episode that the controller's own abort stopped passes the status rule, which
//! asks of every other episode the status COMPLETED. A HELD
//! episode verifies only with its release proof, the manifest its lane receipt ran under, each
//! member [`FIS_DOUBTS`] names falsy under [`crate::python::truthy`], and three digests the episode
//! names: as `lane_receipt_sha256` the SHA-256 of the lane receipt judged here, as
//! `profile_sha256` the [`crate::measurement_frame::canonical`] digest of the pinned
//! fault-injection profile, and as `fis_profiles_sha256` the SHA-256 of the pinned fault-injection
//! manifest file, whose top-level fields admit the controller's targets.
//!
//! `judge` reads the episode's fault window from the lane receipt ([`lane_events`]): each
//! `observed` event a case records carries, under `after`, the controller's latest mark when the
//! lane appended it. The episode verifies only when a `timeout` event's mark equals
//! `effect_window.start_ordinal` and either a `restored` event's mark equals
//! `effect_window.end_ordinal`, past that timeout, or the `stop` event at `stop_under_fault`
//! follows that timeout under the start mark. The episode's `status`, `verdict`, `abort` and doubt
//! flags are the controller's attestation of what the provider reported, which the episode receipt
//! alone records.
//!
//! Hit latency reads FAILED on a pacing handoff or a failed cell outside the publish phase and
//! UNVERIFIED on a preservation handoff alone; a lifted `real-path` gate item reads the hit gate's
//! grade until that grade reads VERIFIED.
//!
//! A rehearsal or tabletop objective for an item decides over a MET or PARTIAL summary, a null or
//! malformed objective reads UNVERIFIED, and a PARTIAL item without an objective reads UNVERIFIED;
//! an objective that names an item outside the package's `items` appears among the refused
//! objectives, and that item keeps its own source's grade. A VERIFIED grade of a package that
//! `check` reports blocked reads UNVERIFIED.
//!
//! Every grade read from a parsed run record carries the mark `run_record_graded` in the receipt,
//! the MISSING of a record of another package id or mode included; an absent record and one its
//! owning judge refuses leave `run_record_graded` unset. A reviewer entry naming another revision
//! than the inputs' `revision` reads STALE, whatever invalidators its item lists; otherwise its
//! item copies its grade. Either way the item is marked reviewer-graded. A gate item other than
//! the lifted `real-path` one, which takes the hit gate's grade, reads VERIFIED once its gate is
//! lifted.
//!
//! Dated evidence (a reviewer entry, a game-day run record, a runbook rehearsal) of an item with
//! `max_age_days` demotes a VERIFIED grade to STALE past that age on `date`, and to UNVERIFIED when
//! the evidence or the inputs carry no date or the evidence postdates `date`, keeping its identity
//! and its reviewer or run-record mark; other evidence binds by revision and digest alone. Aging
//! decides before the `unjudged` demotion, so an aged unjudged record reads STALE.
//!
//! ## The receipt
//!
//! [`judge`] records:
//!
//! - the SHA-256 of the record and of the inputs file; as `judge_sha256` the digest
//!   [`crate::judges::digest`] gives the sources of this module at build time; and the owning
//!   judges' digests;
//! - the pins, and the identity of each piece of evidence under `acceptance`, `lanes`, `hit_gate`,
//!   `fis` and `gamedays`, where a supplied rehearsal or review stands through the grade, reason and
//!   identity of an item that reads it: for refused evidence the reason and the
//!   SHA-256 of each file the readiness adapters read before the refusal (that map covers adapter
//!   reads alone; the acceptance lane reads the verifier's file directly), for the acceptance
//!   receipt its own evidence
//!   identities, and for a GD-2 run record the rerun's seal digest, `run_status` and `verdict` or
//!   the reason no rerun confirms it;
//! - per item its grade, reason and identity, and per domain its unresolved items;
//! - per class row its cells by kind (the worst of its citations by [`ORDER`], EXCLUDED, or
//!   MISSING with the citations that grade nothing, and the cited items marked `unjudged`) and, for
//!   a row delegated to the acceptance record, its class verdict.
//! - each open gate as `{owner, lifts_when, reasons}`, the record's two members for the gate and
//!   the reasons `check` reports for it, and the lifted gates the evidence contradicts: a lifted
//!   `monitors`, `runbooks`, `gamedays` or `real-path` gate whose `LIFT_EVIDENCE` items are
//!   unresolved, and the acceptance gate without an accepted receipt at the revision;
//! - the exception register ([`register`]) with each exception's declared fields and state and its
//!   [`crate::measurement_frame::canonical`] digest, [`valid_until`] and `recommended_verdict`
//!   ([`verdict`]): NOT READY while a floor item is unresolved, an unresolved item has no accepted
//!   exception, an authority role is null or a failure class is listed `unmapped`; READY WITH
//!   EXPLICIT EXCEPTIONS when accepted exceptions cover every unresolved item; READY otherwise.
//!
//! [`register`] accepts an exception only with every [`EXCEPTION_KEYS`] field named, an `expiry` on
//! or after `date`, an unresolved item off the floors, and the risk authority as its approver,
//! apart from its risk owner and from the launch authority. The approver equals the risk
//! authority's text exactly, while the comparisons with the risk owner and with the launch
//! authority set case and surrounding space aside ([`same_person`]). `valid_until` is an inclusive
//! upper bound: the earliest accepted exception expiry or age limit of dated VERIFIED evidence,
//! null when neither applies; an item's invalidator, such as a new revision, ends the
//! recommendation sooner and returns the next wave to a full review.
//!
//! `ready` is true only for READY with no open or contradicted gate; `judge` exits 0 where `ready`
//! is true and 1 where it is false. It exits 2 and writes no receipt on a refused record, inputs
//! file or committed context, or a failed write to `--output`, and a file already at `--output`
//! then stays as it was. A failed write to a standard stream exits 120.
//!
//! `judge` writes the receipt to standard output, or to `--output` where that path is neither empty
//! nor `--`. [`guard_output`] refuses an `--output` that does not resolve, that names the record,
//! the inputs file, a pinned file, a file `judge` read for
//! an inputs entry or a package, comparison or sizing file the acceptance inputs file names, or
//! that lies inside a lane tree either file names. `judge` also refuses any other `--output` at
//! which an entry exists when its check runs ahead of the write.
//! [`crate::hit_gate::write_receipt`] reads the path again ahead of its write and refuses an entry
//! there that is no regular file; its rename replaces a regular file another writer makes there
//! after `judge`'s check, and a rename onto a directory is a fault. The operator keeps other
//! writers off the `--output` path for the run, and a rerun
//! names a new path. The pre-write existence check covers a file a campaign names in turn (a
//! samples file, a
//! receipt or a raw artifact), which its owning judge alone opens; the operator keeps `--output`
//! apart from a path such a campaign names where no file exists.
//!
//! ## The owning judges
//!
//! The owning judges ([`OWNING`]) are ten modules of this crate, nine that grade evidence and
//! `test_run`, the source of the tool `reproduce-test`, each under
//! the digest [`crate::judges::digest`] gives its sources at build time, among them
//! `verify_receipts` and `control_text`, which the lane runner starts as the tool
//! `verify-receipts` of this process's image. `judge` reads that map
//! at its first step and again at its end, and
//! refuses the run where a digest changed between the two reads.
//!
//! The receipt's digest of this module and of each of the ten owning modules is the build's. The
//! shared binary under `target/tools` follows Cargo's fingerprint, which compares file times. For
//! a receipt credited against a revision, run
//! `bash scripts/tool.sh --fresh-build DIR readiness judge`, which compiles the checkout's
//! sources. Use `bash scripts/tool.sh readiness judge` to inspect the record.
//!
//! The receipt's `gameday-judge` entry records the SHA-256 of the running image that the tool
//! `gameday-judge` printed when the rerun of GD-2 started it, or null where no tool printed one.
//! The tool's build from the checked checkout's sources binds the revision. A lane's `judge_sha256`
//! is [`crate::acceptance::lane_judge`], which covers the build's digests of `verify_receipts` and
//! `control_text` alone, and the receipt lists both modules among the owning judges; the verifier
//! starts each checker's judge as a tool of the same image, so the build from the checked
//! checkout's sources binds those judges to the revision. The receipt is a recommendation, and its reader is the named
//! human who authorizes each writable wave in a separate artifact.
//!
//! # `digest`
//!
//! `digest RUNBOOK` prints [`entry_digest`] of the runbook under the checkout's root, the value an
//! entry's `verified_sha256` records, and a line feed, and exits 0.
//!
//! # `decide`
//!
//! `decide` judges an inputs file again, as `judge` does, and writes `rollback.txt` and `start.txt`
//! in the directory `--output` names, the decision files that the deploy gate reads. It judges under
//! the checkout's own record and takes no other. It prints the SHA-256 and the path of each and exits
//! 0. It exits 2 where the judgment refuses or one of its own rules does, and then no file of the run
//! stands. Where a step of the write fails, the sentence names each file that stands. The head of
//! `decide.rs` states what a made file does not show, and `decided` there states the rules in their
//! order.
//!
//! - The inputs are of today, by the UTC day of the one reading of the wall clock, which `decide`
//!   takes behind the judgment.
//! - The receipt that `--receipt` names holds the bytes that this judgment gives.
//! - No gate is open or contradicted, and no item is unresolved without an accepted exception:
//!   `decide` asks [`verdict`] for the reasons that block, and reads neither `ready` nor
//!   `recommended_verdict`. An accepted exception does not refuse a decision.
//! - The launch agent is the record's launch role and is not the change author, by [`same_person`].
//! - The release's target is the `kestrike-owner` of the build record that `--build-record` names,
//!   and that record, read whole, names the receipt's revision.
//! - The start decision ends no later than the receipt's last day, which a receipt has to state.
//! - The rollback decision is made in the same run, for a release with an ID of its own. A release with
//!   no way back takes `--no-way-back`, and its start decision reads `rollback=none`.

mod adapters;
mod check;
mod checkout;
mod citations;
mod classes;
mod command;
mod committed;
mod constants;
mod decide;
#[cfg(test)]
pub(crate) mod decide_support;
mod decode;
#[cfg(test)]
pub(crate) mod documents_support;
mod effect;
mod entry;
mod fis_grade;
mod gameday_grade;
mod gamedays;
mod grades;
mod inputs;
#[cfg(test)]
pub(crate) mod inputs_support;
mod items;
mod judges;
#[cfg(test)]
pub(crate) mod judges_support;
mod marks;
mod pin;
mod reads;
mod receipt;
mod record;
#[cfg(test)]
pub(crate) mod record_support;
mod release;
mod rerun;
mod runbooks;
mod scan;
mod sections;
mod sources;
mod verdict;
#[cfg(test)]
pub(crate) mod verdict_support;

pub use adapters::{FIS_ENVELOPE, Hardware, OwningJudges, Registry, fis_episode};
pub use check::{check, check_gates, contradictions};
pub use checkout::{Modified, checkout_commit, modified_files, stored_bytes};
pub use citations::{
    Citations, cited_readings, cited_sources, linked_source, named, named_sources, production,
    source_citations, source_files, source_readings, untagged,
};
pub use classes::{
    acceptance_cited, check_citation, check_class, check_classes, gameday_kind, one_home,
};
pub use command::{ACCEPTANCE, HIT_GATE, OWNING, OwningKeys, RECORD, run};
pub use committed::{Committed, context};
pub use constants::{INPUT_LIMIT, README, RUNBOOKS};
pub use decode::{decoded, unescape, unquote, unseen};
pub use effect::{
    EFFECT, Effect, HEADER, HEADER_ROWS, Readings, live_rungs, plain, plainly, read_lines,
    readings, routed, shown, stated_effect, stated_status, unlived,
};
pub use entry::{check_entry, check_rehearsal, entry_place, read_index};
pub use fis_grade::{failed_injection, fis_grade, held_doubts, lane_events, witnessed};
pub use gameday_grade::{CONFIRMS, Confirm, confirmation, gameday_grade, independent, unjudged};
pub use gamedays::{GAMEDAY_JUDGES, check_fis, check_gameday_catalog, check_gamedays};
pub use grades::{
    OLDEST, grade_item, handoff_of, hit_grade, hit_stop, runbook_grade, source_grade,
};
pub use inputs::{
    CELL_GRADES, DATED, EXCEPTION_KEYS, FIS_DOUBTS, GAMEDAY_INPUT_KEYS, GRADES, HIT_GRADES,
    INPUT_KEYS, Misplaced, ORDER, PRESERVATION, REAL_PATH, RERUN_KEYS, RESOLVED, REVIEW_GRADES,
    REVIEW_KEYS, SHOWN, VERDICT_GRADES, acceptance_cell, acceptance_stop, bound, check_inputs,
    dated_source, graded, misplaced, unusable, worst,
};
pub use items::{
    RUNBOOKS_ITEM, RUNBOOKS_SOURCE, check_item, check_items, check_launch, item_source,
};
pub use judges::{Adapters, Judges, RUN_TEXTS, guard_output, resolved};
pub use marks::{
    CLOSED, DESTINATION, UNSHOWN, bare, inset, spans, tagged, unled, unlinked, unspanned,
};
pub use pin::pinned;
pub use reads::{Reached, open_beneath, optional_file, pinned_files, readme_text, runbook_file};
pub use receipt::{
    Caller, ENVELOPE, Shown, evidence_identity, index_place, inputs_place, judge, objectives_of,
};
pub use record::{
    ACTION_KEYS, ACTIVATION, AUTHORIZATION, BUDGETS, CLASS_KEYS, Cited, Context, DEFERRED,
    DELEGATE, DELEGATED_FAILURE_CLASSES, DOMAINS, END, ENTRY_KEYS, FAILURE_CLASSES, FLOOR_ITEMS,
    FLOORS, GAMEDAY, GAMEDAY_ACTIONS, GAMEDAY_BOUNDS, GAMEDAY_KEYS, GAMEDAY_MODES,
    GAMEDAY_PREREQUISITES, GAMEDAY_SAFETY, GAMEDAYS, GATE_KEYS, GATES, HARDWARE, HOST_GUARD,
    HOST_STOPS, INDEX, INVALIDATORS, ITEM_KEYS, Index, JOB_KINDS, KEYS, KINDS, LIVE, MODE_KINDS,
    OWNER_INPUTS, PINS, PLATFORM, RECORD_LIMIT, REHEARSAL_KEYS, RESTORATIONS, RESULTS, ROLES,
    RUNBOOK_INDEX, RUNGS, SECTION_KEYS, SEVERITIES, SHARED, SOURCE_KEYS, STANDING, STANDING_PINS,
    STATUSES, SUBJECT, TBD, VERIFIED, applicable, casefold, check_pins, dated, distinct_texts,
    filled, is_name, is_requirement, is_slug, need, need_index, pin_digests, runbook_slug,
    same_person,
};
pub use rerun::{ended, judged_record, rerun};
pub use runbooks::{check_alarms, check_runbooks, entry_digest, monitors, unstaged};
pub use scan::{Block, anchors, blocked, enclosed, heading, line_ends, lines, marks, visible};
pub use sections::{
    Source, cited_anchors, cited_sections, rested_digest, section_spans, sectioned, unresolved,
};
pub use sources::{
    Declaration, Sections, Seen, anchored_source, bound_sources, check_action, check_sections,
};
pub use verdict::{class_cells, lift_contradictions, register, valid_until, verdict};
