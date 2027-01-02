//! This module checks the warm-recovery measurement frame and its policy, and reports a campaign
//! against them.
//!
//! [`run`] serves the commands `check`, `floors`, `report` and `ticket`; the help text of each
//! command names its options. `run` resolves the checkout's top, and each command then parses its
//! arguments before it reads an input file, reads the manifest and the obligation catalog and
//! validates the manifest against the catalog's ids with the hit gate's `check` before it reads the
//! records.
//!
//! # Records
//!
//! The records are four JSON files of `verification/measurement/`: `frame.json`,
//! `statistics.json`, `policy.json` and `revisions.json`; the sizing worksheet `sizing.json` beside
//! them pins the frame and statistics versions it reads. The frame fixes the evidence kinds, the classes, the envelope, the
//! conditional header with the evidence kinds each key applies to, the population and arrival
//! definitions, every measured field with its unit, direction, evidence kinds and one source per
//! evidence kind, the separate recovery stage terms, the C2 calibration terms, the comparison
//! definition (its contrasts, block sets, required report rows and the classes a row is limited
//! to, column labels, verdict names, requalification list, frozen Step 8 rules and the sizing
//! hand-off, whose `owner` is [`SIZING`] and whose fields are the frame's fields or stages), the
//! floor rule, the controls with their predeclared outcomes, the run discipline, the retired axes,
//! the property map, the hit gate's judge `scripts/hit-gate.py` that the frame's `hit_gate` names
//! and the digest of the hit gate's `qualification` object in
//! `scripts/hardware-profiles.json`. The statistics record fixes the units, contrast, strata,
//! horizon, bounds, alpha, power, the block contrast, order bound, pilot floor, bound verdict and
//! drift rules and the open statistical inputs. The policy names the frame and statistics versions
//! by SHA-256 and holds the family, the per-outcome unit, normalization, boundary and smallest
//! effect (the smallest effect and the budget rows are in the row's unit), H and F, the readiness
//! fill band and windows, the request deadline, the request tail's edge thresholds, the cold
//! class's zero retained hits, one budget row per class and family member, the calibration's
//! foreground reservation and the campaign authority. `revisions.json` logs every version of the
//! frame, statistics and policy records with the SHA-256 of its bytes, in order from version 1.
//!
//! A commit can also hold `claimed-improvement.json` in that directory, and so registers at most
//! one term: the one whose improvement a campaign that measures the commit may claim where the
//! campaign names a target under a policy version above 6. The file is one JSON object of exactly
//! the members `class`, `field` and `stratum`, each a filled text taken as written, the stratum one
//! of the hit gate's phases or `all`, as `{"class": "warm-takeover", "field": "rto", "stratum":
//! "all"}`; a commit with no such file, or with one off that form, registers no term. It is none
//! of the four records: no pin names it, the log holds no entry for it and `check` does not read
//! it. `report` reads it at the commit of such a campaign alone, as `target` below states.
//!
//! [`FIXED`] holds the canonical SHA-256 of each record's content apart from its owner inputs:
//! [`fixed`] hashes the record with its version, pins, envelope values other than E_max,
//! population manifest, the sources of every field, stage and calibration
//! term, qualification digest, statistical inputs, each family member's unit, normalization,
//! smallest effect and, H and F apart, boundary, budgets, readiness inputs, class list, F's
//! percentile and budget, the declared edge thresholds, the foreground reservation and the
//! campaign authority nulled, so a relogged record that changes a definition, a field's unit, a
//! direction, a rule or a label passes only once [`FIXED`] holds its new digest. [`check_frame`],
//! [`check_statistics`] and [`check_policy`] also check these rules: the classes, envelope and
//! header keys, the family, the stages, the quantiles and the 4,000-request floor example, the
//! floors, the controls, the retired axes, the run identity, R6's ceilings (p90 below 1 ms, p99
//! below 3 ms, a large-object p99 below 5 ms), the samples readers and the bound and
//! edge-interval rules [`level()`] and [`wilson`] implement and the censoring rule [`per_request`]
//! applies.
//!
//! # `check`
//!
//! `check` validates the four records against the manifest's qualification and prints the open
//! items. Each null input and each provisional choice blocks a passing quantitative verdict.
//! `check` validates the form of a ticket or a hand-off source; for a field backed only by such
//! sources, the field's owner tracks the producer. `check` exits 2 when a record's version or the
//! SHA-256 digest of its bytes differs from the corresponding value in the latest revision log
//! entry for its kind. A value change, such as an `accepted` status for a provisional alpha or
//! power, changes the record's digest, so the log's last entry must hold the new digest; with
//! `--base REV` and a log Git finds at REV, a record whose digest that log does not hold last needs
//! a new version behind that log's entries. With `--base REV`, each kind's list in the log
//! committed at REV must be the start of the current list of that kind; `check` exits 2 where REV
//! names no commit, as a name that Git resolves to a blob or a tree does (`HEAD:notes`), as a name
//! of a path in a tree or in the index does whatever entry stands at the path with `^{commit}`
//! behind it, and as a
//! name that opens with `:/` does, Git's search of every ref for a commit by its message, or where
//! the log Git finds at REV is no readable blob, passes the blob limit,
//! is no JSON or lacks a list for a kind, and skips the prefix check where Git's listing of the
//! commit REV resolves to holds no entry at the log's path. The log is read at the commit that REV
//! first resolved to, so a branch or a tag that moves or goes while `check` runs changes nothing
//! of the comparison. A Git that fails at the lookup, at the listing or at a read of the blob,
//! with another end than its answer or with an error reported beside it, ends `check` with exit 2
//! and no comparison skipped: a tree that Git cannot read on the way to the log is such a
//! failure, and no base without a log. Git reads REV under the caller's locale, so a search of
//! messages, `^{/<text>}`, matches by the caller's characters.
//!
//! The frame takes no answer from a reply
//! beside which Git reports an error: such an error ends a read of a commit or of a blob as a
//! fault, and the listing of the tracked files as its refusal. Of a reply it compares the count
//! of a blob's bytes with the size Git gave, the bytes with the id of the entry, and a path's
//! listing with one record of that path. The frame verifies the object
//! store and the index no further than the Git commands it starts do, so a store or an index
//! written off Git's form that Git reads without a word is outside what the frame claims.
//!
//! A producer source, and a campaign source that names a path and a symbol, must resolve to a
//! declaration in the repository. For a Rust file, `crates/source-anchors` lists its items, named
//! fields and enum variants and marks each one gated out of every build without `test` by its own
//! attributes or an enclosing item's: a `cfg` whose predicate the lister decides false, a
//! `cfg_attr` whose predicate it decides true and that applies such a `cfg`, or a test attribute.
//! The lister decides a predicate from the literals `true` and `false`, the option `test`, which
//! is false, and `all`, `any` and `not` over them; a predicate whose value rests on another option
//! is undecided, also where it has one value in every build without `test`, as
//! `any(test, all(unix, not(unix)))`. The symbol must be one of the listed declarations, and a
//! producer's must be one the lister tags `production`
//! and stand in a production file. `check` gives the lister the file's text with each byte
//! sequence that is no UTF-8 replaced by U+FFFD, and refuses a Rust file whose text, so decoded,
//! does not parse. `check` reads Rust sources alone and starts no interpreter. It judges the path
//! and the symbol of such a source in one order, which begins behind the check of the source's
//! keys and, for a campaign, of its computation: a source with a path and no `symbol` key is
//! refused there, a producer with `a producer names other keys than a path and a symbol` and a
//! campaign with `a campaign source names no computation or more than one anchor`. In that order
//! a path or a symbol that is no filled text is
//! refused first, with `names no path and symbol`; then a symbol that has no declaration's or
//! variant's form; then a cited path that ends in `.py`, with `source <path> is a Python file, and
//! this check reads Rust sources alone`, whatever the file holds and whether or not it exists;
//! then a path that does not resolve inside the repository; then a path that resolves to a name
//! ending in `.py`, with the same sentence; and then a path that resolves to a name that is `.rs`
//! alone or does not end in `.rs`, with `source <path> is no Rust file, and this check reads Rust
//! sources alone`.
//!
//! A producer's Rust file must also be a module of a build without `test`: a chain of ungated
//! `mod name;` lines leads from a crate root down to the file. `check` recognizes these crate
//! roots: `src/lib.rs` or `src/main.rs` under the directory that holds `Cargo.toml`, a file in
//! `src/bin` or the `main.rs` of a directory there, and a file whose module directory holds
//! `Cargo.toml` where no tracked `mod.rs`, `lib.rs`, `main.rs` or file named for the directory
//! stands above it. A file's module directory is its own directory, or for a `mod.rs` the
//! directory above it. `check` refuses a file that a tracked file above it leaves undeclared, and
//! a file with no file above it and no `Cargo.toml` in its module directory, including targets
//! with custom paths in `Cargo.toml`.
//!
//! `check` reads three members of `Cargo.toml`. A `lib` table whose `path` names another file makes
//! `src/lib.rs` an ordinary module file. With `autobins = false` in `package`, `src/main.rs` and
//! each file of `src/bin` is a root where a `[[bin]]` entry names it by its `path`, or gives a name
//! without a `path` that Cargo matches to that tracked file alone. An entry of `src/bin` whose name
//! starts with a dot is a root by such a `path` alone. The roots these three members give require a
//! manifest that parses as TOML. A `lib` of a type Cargo refuses makes `src/lib.rs` an ordinary
//! module file, and a `bin` of such a type empties the roots the `bin` entries give. The check
//! assumes a manifest Cargo accepts, which the workspace build checks for each member on every
//! head. Four manifests build outside that workspace: `crates/kestrike/fuzz/`, which the
//! fuzz-smoke lane builds, `verification/reach/tool/`, `verification/genmc/packages/kernels/` and
//! its package `ops/`. The
//! reader is the TOML 1.1 parser `DeTable::parse` of the `toml` crate; a text that starts with
//! U+FEFF, or that holds an integer without a digit or with a digit outside its radix, reads as
//! invalid TOML. Cargo's discovery also takes workspace inheritance, `autolib`, a `[[bin]]` that
//! assigns the package name to another path, and which file beside the manifest Cargo builds, so
//! the check takes as a root each file whose module directory holds a tracked `Cargo.toml` and
//! that has no tracked file above it, a wider set than Cargo builds.
//!
//! A `#[path = "name"]` attribute on a `mod` line of a file in the target's own directory places
//! the target when the `mod` line carries the attribute directly or through a `cfg_attr` whose
//! predicate the lister decides true. Where the lister decides false the predicate of every `path`
//! attribute of an ungated line, the line declares the module's own file and gates each file an
//! attribute names; an undecided `path` predicate disqualifies the line as a module declaration.
//! The walk takes a file above or beside the target, and a
//! manifest, only where Git's index lists its name, and reads that file's type and bytes from the
//! working tree; outside a Git checkout `check` refuses with `the tracked files
//! cannot be listed`. The walk opens a file above or beside the target only where `lstat` reads a
//! regular file, so a tracked symbolic link declares no module. `check` reads the target's own
//! bytes from disk, tracked or not. The target is a default root by its place beside a tracked
//! manifest, and a binary's name makes it a root only where it is the one tracked file the name
//! matches.
//!
//! `check` refuses as undeclared a module file declared with a `#[path]` attribute that names a
//! directory or stands under a `cfg_attr` whose predicate the lister leaves undecided, a file
//! that a `mod` line names beside either attribute or beside a `#[path]` whose value, holding
//! without `test`, is no string literal, a `mod.rs` that a `#[path]` attribute names, a file
//! declared from inside an inline module, and a file whose one declaring file is a tracked
//! symbolic link, as it does a default root, such as `src/lib.rs`, below a manifest that reads
//! as invalid TOML and so gives no root; a `mod.rs` whose module directory holds a tracked
//! `Cargo.toml` and that has no tracked file above it is a root. `check` reads a declaration that only a macro
//! expansion produces as absent, and an item under a `cfg` whose predicate the lister leaves
//! undecided as production, a predicate no build satisfies included.
//! The walk decodes each file it reads above a walked file and each file beside one that
//! [`PATHED`] matches, and refuses bytes that are not UTF-8 at once and from any depth.
//! The sizing worksheet's check leaves out a `const` item whose file the walk finds undeclared and
//! refuses one whose file's only ungated declaring line stands in a file for which the walk above
//! found no placement, though a build can compile that file.
//! The sizing worksheet's check requires the resolved file name of a `const` item's source to end
//! in `.rs`. The worksheet's scan of a crate refuses an entry whose name ends in `.rs` and that is
//! a symbolic link to a regular file, tracked or untracked, and an entry that is a symbolic link
//! to a directory, whatever stands below that directory. The scan passes over a link whose target
//! is missing. The scan refuses an entry whose listing, kind or link status fails with `EACCES`
//! or `EPERM`, including when the entry is the crate's own directory. The scan tests each `.rs`
//! name for a regular file and propagates an error of that test as a fault.
//!
//! Resolving a Rust source builds `crates/source-anchors` for the host (`cargo build --quiet
//! --release --message-format=json-render-diagnostics --package source-anchors --target
//! host-tuple` in the build directory of its [`Sources`] value, with `CARGO_ENCODED_RUSTFLAGS`
//! empty) and runs the built lister on each source text. A [`Sources`] value keeps the built
//! lister's path and each source text's rows once they succeed, until a setter of its Cargo, its
//! limit or its blob limit clears them; one
//! run of a command makes one [`Sources`] value. Every command runs the check, so every command
//! needs the Rust toolchain.
//!
//! # `floors`
//!
//! `floors` prints the floor kind of each reported quantile for a stratum of N requests: with
//! `e = N (1 - q)` expected exceedances, `e >= 10` is `quantile`, `1 <= e < 10` is `edge`, and
//! `e < 1` is `beyond the sample`. A report gives an `edge` quantile as the Wilson rate of the
//! values at or above that quantile's edge threshold, or the reason `the policy declares no edge
//! threshold for this quantile`. Both edge maps are keyed by quantile, and a null entry declares no
//! threshold. For hit latency, each non-null entry of the policy's `h.edge` names a member of the
//! bound run's workload in the manifest's qualification. That member holds the quantile's threshold
//! in milliseconds; for the request tail, each non-null entry of the policy's
//! `request_tail_edge_ms` holds the number itself.
//! `floors` also prints the family size m, the per-tail level `familywise_alpha / (2 m)` and z, the
//! negated standard normal quantile of that level, and every Wilson
//! interval of a report takes that z. The Wilson interval is descriptive: its nominal coverage
//! assumes independent requests, and an open-loop stall delays every request scheduled during it.
//!
//! # `report`
//!
//! `report` reads a campaign file the campaign driver writes and writes a receipt whose `verdict`
//! is `fail`, `inconclusive`, `handoff`, `exploratory` or `retained`, exiting 1. It exits 2 and
//! writes nothing for a refused input: malformed records, manifest or campaign, or a campaign
//! naming a frame, statistics or policy version the log does not hold. `report` checks the shape of
//! every supplied campaign field, with at most 4,096 hosts and 4,096 cells, before it reads the
//! policy pin.
//!
//! - `policy`, `frame`, `statistics`: `{version, sha256}` of each record the runs were registered
//!   under. When a campaign omits `policy`, `report` returns `exploratory`. A campaign naming an
//!   earlier logged policy reads `retained` where its revision's commit holds the three records it
//!   names, the policy record there states the pin's version, or states none under a pin at or
//!   below version 6, and its campaign id is the one that
//!   `campaign` below derives for it, where its revision and, for a revision contrast, its baseline
//!   each resolve to themselves as a commit, as `revision` and `baseline` below state, and, where
//!   its pin names a version above 6 and it names a
//!   target, that commit registers the target's term as `target` below states: it is registered
//!   under that version, and its receipt records that registration alone. A receipt issued under
//!   the campaign's own policy version shows whether it was judged, and with what verdict.
//!   `report` refuses such a campaign where its commit holds the three records it names under
//!   their pinned digests and its frame or statistics pin differs from the one the policy record at
//!   that commit names.
//! - `revision`, `{commit, patch_sha256}`: the 40-hex commit and the SHA-256 of the out-of-tree
//!   patch, which for an unpatched build is the SHA-256 of no bytes. `report` reads a record at the
//!   commit only where Git, in the checkout `report` runs in, resolves the id to itself as a
//!   commit. Forty digits spell every SHA-1
//!   object id. For an id that Git resolves to another commit, as it peels the id of an annotated
//!   tag that ends at a commit, the receipt's reason opens `revision '<id>' is the id of no commit:
//!   it resolves to commit <commit>`; for an id that Git resolves to no commit, as in a clone that
//!   lacks the commit and for a tag that ends at a tree or a blob, it opens `revision '<id>' names
//!   no commit of this repository`. The reason stands in the place of every record read there and
//!   ends `, so nothing shows the records preceded the runs`; a campaign whose pin names a version
//!   above 6 and that names a target draws a second reason, which opens the same way and ends `, so
//!   the registered target is unestablished`. The receipt so credits a record to a commit's own id
//!   alone, and a receipt with such a reason binds no gate samples. A commit that lacks one of
//!   the three records the campaign names at `verification/measurement/`, or holds it under
//!   another digest, gives a reason of the receipt and binds no gate samples; the commit is the
//!   hit gate's candidate, whose hash seeds every run's schedule and workload, so the records
//!   precede the runs. For a campaign whose pin names a version above 6 and that names a target, a
//!   commit that does not register the target's term, as `target` below states, gives a reason of
//!   the receipt and binds no gate samples as well.
//! - `campaign`: `measure-` and the first 16 hex digits of SHA-256 over the digests of the frame,
//!   statistics and policy the campaign names, the commit and the patch digest, and a revision
//!   contrast's baseline commit and patch digest, joined by `/`. A campaign whose policy pin names
//!   a version above 6 adds three parts where the cell key of its `target` decodes, names one of
//!   the classes and holds a filled text for its field and for its stratum: the key's class, its
//!   field, and its stratum where that is one of the hit gate's phases or `all` where it is not,
//!   since every other stratum selects all postures of the class. Any other key adds no part, a key
//!   whose own text holds a lone surrogate among them, and a campaign under policy version 6 or
//!   below leaves its target out of its id. The pin decides the id's form, so a later policy alone
//!   leaves a campaign's id as it was; the id stands while the list of phases and the reading of a
//!   cell key stand. A pin whose version differs from the one the policy record at the campaign's
//!   commit states is a reason of the receipt, and so is a pin above version 6 over a record that
//!   states none. `report` derives the id of a campaign that names a policy from the campaign file
//!   alone and names it in a reason of the receipt where the campaign's own `campaign` differs.
//!   Where
//!   the field or the stratum of a key that adds its parts holds a lone surrogate, which has no
//!   UTF-8 form, `report` exits 2 with that fault on standard error and writes no receipt. Where
//!   the decode of a cell key fails a reservation of memory, `report` writes no receipt and
//!   refuses as it does where the parse of the campaign's JSON fails one, with an empty sentence:
//!   for the target's key under a pin above version 6, for a cited cell's key and for a judged
//!   cell's key. A key that is no JSON names no cell, unless its parse fails a reservation ahead of
//!   the syntax error: the failed reservation outranks it, as `identity_values` states. As for every
//!   refusal of the command, the exit is 2 where the refusal line reaches standard error and 120
//!   where that write fails.
//! - `header`: every path checks that a supplied header is an object. Under the records' policy its
//!   keys must exactly match the frame's conditional header keys, and a value off its type or the
//!   frame's envelope, or a rate off the qualification's offered rate, is a reason of the receipt
//!   that demotes the gate's result; a key that a cell's effective header leaves null makes that
//!   cell inconclusive where the key applies to its evidence kind.
//! - `hosts`, `[{id, instance, cpu_family, physical_cores, jobs, clock, reference, outcome}]` with
//!   `outcome` a `{path, sha256}`: each host's lane instance and reference-workload outcome file. A
//!   host counts only when its CPU family is the header's (when the header declares one), that
//!   file's SHA-256 equals the one admitted reference host's of its CPU family and its jobs are at
//!   most its physical cores; `clock` is `trusted` or `untrusted`, and the entry of an untrusted
//!   host's cell holds `degraded` true where it holds an effective header. The core counts, the
//!   clock and the outcome file are the driver's declarations.
//! - `controls`, `{name: {observed, evidence: {path, sha256}}}` for every frame control: a missing
//!   control, an evidence file off its digest or an observed outcome other than the declared one
//!   names its fault; a matching outcome remains inconclusive because `report` treats it as a
//!   driver declaration. `report` computes the `aa` and `calibration-drift` controls from the null
//!   blocks' and the calibration's declared values, which read unreached without a contrast, and
//!   uses their campaign entries for the shape check alone. A computed outcome that matches its
//!   declared one still
//!   withholds ranking and PASS, since those values are the driver's declarations.
//! - `hit_gate`, optional `{path, sha256}`: the hit gate's campaign file, which
//!   [`crate::hit_gate::judge`] judges under the manifest. The receipt's `hit_gate` reads
//!   inconclusive, or `handoff` when the gate hands off preservation, because every control
//!   leaves a reason. The binding adds a reason for another candidate, for a role's instance that
//!   no admitted host names, for an untrusted client
//!   clock and for samples that two runs carry; the report adds one where the registration or the
//!   campaign id is unestablished, the baseline of a revision contrast does not resolve to itself
//!   as a commit, or the commit of a campaign above version 6 that names a target
//!   does not register it, and otherwise one for the header and the controls, and one more
//!   for a patch where the campaign names a hit-gate file. A revision contrast's bound verdict
//!   reads for H the binding's result, ahead of the report's demotions,
//!   since the contrast's validity faults withhold a decision and an underived control withholds
//!   PASS alone. Gate samples bind cells only when the gate's candidate is the campaign's commit,
//!   the registration and the campaign id stand, the baseline of a revision contrast resolves to
//!   itself as a commit, the commit registers the target that a campaign
//!   above version 6 names, the campaign is unpatched and every role of their
//!   gate cell ran on an admitted host: the gate's lane
//!   credits a run only from an unmodified tree of its revision.
//! - `cells`, `[{class, field, stratum, evidence, host, samples?: {path, sha256}, header?}]`:
//!   `header` overrides campaign header keys that apply to the cell's evidence kind. A cell whose
//!   effective header holds a value off its type or the frame's envelope, a rate off the
//!   qualification's offered rate, a CPU family other than its host's, or a platform row that is
//!   unsupported or outside the manifest names that reason. A cell whose evidence kind its field
//!   leaves out reads inconclusive with that reason. H and the request tail alone have a reader,
//!   the hit gate's samples; every other cell reads inconclusive. A samples cell reads samples the
//!   hit gate admitted for a non-null candidate-arm run of a decided gate cell where the run's
//!   phase is the cell's stratum and the run's client instance is the cell host's. A platform
//!   row's reason stands in the cell's reasons beside the summary. Each such cell reads its
//!   samples file and checks it against its digest; the samples reader runs once for each digest,
//!   on the first file that passes, and its result, a refusal included, serves every later cell of
//!   that digest whose own file passes that check. Its summaries follow the floor rule: H over the
//!   routed owner's hits, whole and by
//!   record size, with the routed and the residual-owner counts by outcome, and the request tail
//!   over every request, one tail per outcome with routed and residual counts. A hit-gate run binds
//!   a cell to its phase and client alone, so every samples cell also reads inconclusive, its
//!   recovery class, platform row and CPU identity unbound; its summaries describe the admitted
//!   samples for reporting only.
//! - `contrast`, optional `class` or `revision`: a class contrast runs the volume-loss control as
//!   arm A and the block's class as arm B on one build under the block's posture and reports
//!   descriptive bounds; a revision contrast runs `baseline`'s build as arm A and the campaign's
//!   commit as arm B on the block's class and posture and takes the bound verdict. Blocks, a
//!   calibration and a safety manifest belong to a campaign with a contrast alone.
//! - `baseline`, `{commit, patch_sha256}` of a revision contrast's arm A, and only of one. For a
//!   campaign that names a policy, `report` makes one read at the baseline: it asks Git, in the
//!   checkout `report` runs in, to resolve `commit` to itself as a commit. An id that Git
//!   resolves to another commit and one it resolves to none each draw a reason that opens with the
//!   sentence `revision` above states for it and ends `, so the
//!   campaign's baseline is unestablished`: under an earlier policy the campaign then reads
//!   `inconclusive` and not `retained`, and under the records' policy the bound verdict reads
//!   `INCONCLUSIVE` and no gate sample binds. Whoever reports a revision contrast therefore needs
//!   both commits in the clone: a shallow clone of the candidate that lacks the baseline's commit
//!   draws that reason. A baseline equal to the campaign's revision, where that commit id is a
//!   commit's own, runs one build as both arms: it is a comparison
//!   reason, so the bound verdict reads `INCONCLUSIVE`. Equal arms whose commit id fails that check
//!   draw the reasons of that id in that reason's place.
//! - `target`, a revision contrast's optional `{receipt: {path, sha256}, cell}`: the
//!   measurement-frame receipt and the cell key of the binding term the optimization attacks; the
//!   receipt must hold that cell, whose identity values name the target's class and field. Under a
//!   policy version above 6, the receipt's entry for that cell must also hold one of the four
//!   evidence kinds, which a report writes for a cell whose field, class and kind it knows and
//!   whose field admits that kind, and for no other cell, and the cell key must name the receipt's
//!   campaign as a nonempty text. The frame the campaign is judged under must then define the
//!   key's field, as a field or as a stage; the key's class must be one that frame does not
//!   exclude for the field: a class that `comparison.row_classes` lists for the field, where
//!   it lists the field, and never the cold class for the warm-only retained-hit recovery or held
//!   capacity; and the frame's term of that name must admit the entry's evidence kind and the
//!   evidence word of the key. These tests show that the judging frame defines the key's field,
//!   does not exclude the key's class for it, and admits the key's evidence word and the entry's
//!   kind, and not that the receipt is genuine. The conditions under a policy version above 6 are
//!   conditions of the citation alone: an id that takes a target takes the class, the field and
//!   the projected stratum of the key, as `campaign` above states, whether or not the target
//!   resolves. Under a
//!   policy version whose campaign id takes the target, the target must be named before the blocks
//!   are scheduled, since the id that seeds their orders holds its class, field and posture
//!   selection; that is what the frame requires, and nothing the seed proves. The campaign's
//!   commit must register the target's term: its tree holds
//!   `claimed-improvement.json` under `verification/measurement/`, in the form the records' section
//!   states, with the key's class, its field, and its stratum where that is one of the hit gate's
//!   phases or `all` where it is not. A commit that holds no such file, a refused read of it, a
//!   file off that form and a file of another term are each a reason of the receipt, also where
//!   the target's key names no term: under a later policy the campaign then reads `inconclusive`
//!   and not `retained`, and under the records' policy the bound verdict reads `INCONCLUSIVE`.
//!   For a campaign judged under the records' policy, a block that the campaign lists in
//!   another order than the derived id seeds is a comparison reason, and the bound verdict then
//!   reads `INCONCLUSIVE`. The listed order is the driver's declaration: blocks listed in the
//!   seeded order do not show that they ran in it, whole blocks relisted in the order a rewritten
//!   id seeds draw no reason on the id or the order, and a group of one block has one order under
//!   every id. The tree of the commit fixes at most one term all the same, so a campaign that names
//!   another term there draws the registration's reason, relisted or not. The registered term can
//!   be one the commit inherits and no choice made anew, and it dates neither the commit nor the
//!   blocks. A second commit that registers the other term gives no such reason, and a campaign
//!   there leaves H undecided without hit-gate runs of that commit. No check ties a block to the
//!   builds of its arms: blocks relisted in the order that the id of another baseline or patch
//!   digest seeds read as that campaign's.
//! - `safety`: the hit gate's AWS safety manifest, which [`crate::hit_gate::safety_gaps`] judges,
//!   whose standing or created resources cover every campaign host's instance and every volume the
//!   blocks and the calibration name, plus `host_hours`; its budget and host hours must lie within
//!   the policy's campaign authority, and a null authority approves nothing. The volumes are the
//!   driver's declarations.
//! - `calibration`: `{start, end}`, each `{host, volumes, evidence: {path, sha256}, values: {term:
//!   {value, uncertainty}}}` for every C2 term of the frame, a positive finite value with a
//!   non-negative finite uncertainty, the half-width in the term's unit of the interval the driver
//!   declares to hold it. Both phases run on one admitted host with a trusted clock that ran a
//!   usable block, measure the same volumes and name two evidence digests. The drift control
//!   applies the statistics' drift rule to each term. The values and uncertainties are the
//!   driver's declarations: `report` checks the evidence digests alone.
//! - `blocks`: `[{set, class, posture, order, hosts, volumes, positions: [{arm, run, evidence:
//!   {path, sha256}, outcomes}]}]`: `set` is `"null"`, `"pilot"` or `"held-out"`, `posture` one of
//!   the hit gate's phases, `order` `ABBA` or `BAAB`. A block's seeded order is the arms of slots
//!   `4i` to `4i + 3` of [`schedule`](crate::hit_gate::schedule) under the derived campaign id, the
//!   cell
//!   `(set, class, posture)` and the counts `{null_blocks: 0, blocks: n, repeats: 1}`, `i` its
//!   index and `n` the count of the blocks the campaign lists for its set, class and posture. A
//!   block whose `order` differs from its seeded order, whose positions' arms spell a different
//!   `order`, with an unadmitted host, that carries a run id or an evidence digest another
//!   position also names, whose evidence fails [`evidence_problem`], that names no class, or that
//!   runs the cold class outside the null set of a class contrast is unusable, and each failed
//!   check is a reason of the comparison section. `outcomes` maps each family member outside the
//!   hit gate's readers, except the warm-only retained-hit recovery and held capacity wherever an
//!   arm runs the cold class, to a positive value in its policy row's unit, `{"censored": v}` when
//!   the value is worse than `v`, or for a member with levels one such value per level keyed by the
//!   level's decimal text; any other key is a reason of the comparison section. A block on a host
//!   with an untrusted clock is degraded and drops its contrast for each member whose field's or
//!   policy row's unit is [`timed`]. The arms, the placement and the values are the driver's
//!   declarations: `report` checks the evidence files' digests alone, so every bound verdict stays
//!   below PASS.
//!
//! `report` opens each path as given, so a relative path resolves against the working directory.
//!
//! For a contrast, each class and posture stratum and each block member (and level) of
//! [`member_keys`] takes a paired log contrast for each block whose every position holds the
//! member's value, and a distribution-free order-statistic bound on the median contrast at
//! `familywise_alpha / (2 m L S)` per tail over the null blocks and over the held-out blocks, `L`
//! the count of the field's levels or 1 and `S` the count of the statistics' declared comparison
//! strata, or of the campaign's strata while none are declared, and 1 at least. A bound decides
//! only where the statistics declare the comparison strata and the campaign's strata are those.
//! The A/A control reads null when every entry with held-out contrasts holds an A/A bound within
//! plus or minus its tolerance, every A/A bound is finite, and every A/A bound covers zero; a
//! finite bound requires a positive order rank for the null blocks at the per-tail level, one
//! bound excluding zero reads not-null, and a contrast with no A/A bound reads unreached. The
//! held-out blocks must number the statistics' fixed
//! horizon; the pilot blocks set the tolerance from the smallest effect and their arm A median in
//! the member's direction. With a finite positive tolerance and at least two exact pilot
//! contrasts, the floor is the least count n up to 4,096 whose order rank k is above 0 and whose
//! `P(Binomial(n, q) < k)` is at least the power, q the exceedance of the tolerance by a normal
//! contrast of median zero and the pilot's standard deviation; where no count qualifies, or where q
//! is 0.5 or more and the power is above the per-tail level, the floor is null and the reason
//! `no horizon up to 4096 blocks reaches the power` says so. The horizon
//! must reach the floor and that planning power itself. A stratum whose blocks run on more than
//! one host set, a null or pilot block missing the member's value and an open F or readiness input
//! each keep the bounds they reach from deciding; a hardware header key left null and an
//! unsupported platform row are reasons of the comparison section, which withhold a revision
//! contrast's bound verdict; null owner inputs leave a bound unscored.
//!
//! # The receipt
//!
//! The receipt holds the envelope, the frame, statistics and policy pins the campaign names (null
//! where it names none), `records` with the committed pins, `manifest_sha256` (the SHA-256 of the
//! manifest file's bytes), `campaign_sha256` (of the campaign file's bytes), `judge_sha256`, the
//! campaign's own `campaign` member, the open items, the frame's reasons and the verdict.
//! `judge_sha256` is the frame judge's build-time digest, [`digest`](crate::judges::digest) of
//! `measurement_frame`: the SHA-256 of one line for each hashed file of `src/measurement_frame/`,
//! the files named `*.rs` or `*.json` other than those named `*_tests.rs`, `*_support.rs`,
//! `*_recorded.json` or `recorded*.json` and other than `replay.rs` and `tracked_tree.rs`. `ticket`
//! compares it as part of the whole receipt.
//!
//! A receipt read under the records' policy also holds the hosts' admissions, `hit_gate`, the
//! cells and the per-class outcomes. `hit_gate` holds its verdict and the reasons the binding and
//! the report add; once the hit gate judged its campaign file it also holds `gate`, the gate
//! receipt's provenance of [`GATE_PROVENANCE`] with the gate's own `judge_sha256` (the hit gate
//! judge's build-time digest, [`digest`](crate::judges::digest) of `hit_gate`, over the hashed
//! files of `src/hit_gate/`), its open items, its reasons and each gate cell's verdict and
//! reasons, `receipt_sha256`, the [`canonical`] SHA-256 of the whole gate receipt, and the
//! preservation handoff when there is one.
//!
//! Each cell's key is the JSON array text of its [`IDENTITY`] values: the derived campaign id, the
//! commit, the patch digest, the CPU family the campaign declares for its host or `undeclared`, its
//! class, field, stratum, evidence kind and host, its samples digest or null, and its effective
//! N_max for hardware and simulation evidence or null; a cell repeating a key is dropped with a
//! reason of the receipt.
//!
//! The receipt also holds `columns`, one object for each evidence kind in the order `model`,
//! `simulation`, `hardware` and `store`, of `header`, `label` and `rows`. `header` holds the
//! campaign header's values of the keys that apply to that kind. The store column's `label` is
//! always the label that the store entry of [`COLUMNS`] holds, and the hardware column's is the
//! hardware entry's label unless the header's platform row and the effective
//! row of every hardware cell whose entry holds its effective header are supported manifest
//! rows; the other labels are null. `rows` holds, for each class, one row `<field>/<stratum>`
//! for each required term and stratum of the frame's `comparison.cells` whose term admits the
//! kind, limited to the classes that `comparison.row_classes` gives the term; a row reads `unrun`
//! until a cell of its kind, class, field and stratum fills it with its verdict, and each later
//! such cell with the worse of the row's verdict and its own. A cell outside the required rows
//! stays in `cells`.
//!
//! `ranking` holds `withheld`, one reason for each frame control, a control that reports or
//! derives its declared outcome included, since `report` takes each outcome as the driver's
//! declaration, so every such receipt withholds the ranking. `sizing` holds `owner`, the owner
//! the frame names, [`SIZING`], and `cells`, the keys of the cells whose field the frame's
//! `comparison.sizing.fields`
//! names (`store_requests` and `checkpoint_units`). For a contrast, `comparison` holds the
//! contrast, the measured revision and baseline, the block counts by class, posture and set, the
//! calibration, the bounds by class and posture, the reasons and `declared`, the sentence that the
//! block outcomes and calibration values are the driver's declarations; a revision contrast's
//! also holds `ticket`: the cited target, the bound verdict, whether it merges as a performance
//! change (only `PASS`), each member's verdict, the frame's requalification and frozen rules and
//! the ticket's reasons.
//!
//! `UNACCEPTABLE_REGRESSION` needs a standing campaign (its registration and id, a revision and a
//! baseline that each resolve to themselves as a commit, the target its
//! commit registers where the campaign stands above version 6 and names one, its header and
//! platform row, every control except one whose declared outcome no judge derives, the AWS safety
//! manifest and authority, a baseline other than its own revision, the blocks, the calibration and
//! the target), every class and posture stratum holding every member key, and one regressing
//! member. `PASS` requires a standing campaign, every member key in every class and posture
//! stratum, every control derived, block values derived from their evidence, a frame whose
//! envelope and population manifest contain only non-null values, accepted alpha and power, at
//! least one bound, every member passing, H by the hit gate's `pass` where the gate judged the
//! baseline's commit and both builds are unpatched, a derived request-tail bound, and the target's
//! member bounded below zero. `report` uses the driver's declared control outcomes and block
//! values, so every revision contrast reads `UNACCEPTABLE_REGRESSION` or `INCONCLUSIVE`. The
//! `exploratory` and `retained` receipts, and the `inconclusive` receipt of a campaign under
//! another policy, contain campaign-level metadata only.
//!
//! The receipt's `outcomes` holds one verdict for each class and family member, the verdict of
//! [`outcome`]: H's reads `inconclusive`, since the hit gate judges no recovery class; F's reads
//! `unscored` while the policy's `f.budget_ms` is null; the cold class's retained-hit recovery and
//! held capacity read `inconclusive`, since it retains no hit and restores no capacity; any other
//! member reads `unscored` while its budget row is null. F and those members read `inconclusive`
//! once they hold a budget. The receipt's verdict is the worst, in the order `handoff`, `fail`,
//! `inconclusive`, of `inconclusive`, one `inconclusive` for each host that is not admitted,
//! `fail` for an `UNACCEPTABLE_REGRESSION`, the hit gate's verdict as the report demotes it, each
//! cell's verdict and each outcome, `unscored` read as `inconclusive`, so it reads `handoff`,
//! `fail` or `inconclusive`.
//!
//! # `ticket`
//!
//! `ticket` refuses a gate head that is no 40-hex commit, reads the receipt file once, reports the
//! campaign again under the records and the manifest it reads, as `report` does, and refuses a
//! receipt file whose bytes differ from the text of the receipt it derives. That text depends on
//! the frame judge's build-time digest, the hit gate judge's where the gate judges the campaign's
//! `hit_gate` file, the manifest, the records with their policy, the commits the checkout holds,
//! since a revision or a baseline that does not resolve to itself as a commit there is a reason of
//! the receipt, the file of the registered target
//! at the commit of a campaign above version 6 that names a target, and the evidence files the
//! report reads.
//!
//! `ticket` then prints the block of the derived receipt that ends with the line `Gate head: SHA`
//! and a line feed: the cited campaign artifact and cell, the bound verdict, whether it merges as a
//! performance change (only `PASS` does), the measured candidate and baseline, each member's bound
//! against its tolerance (`unbounded` for a null side, `unscored` for a null tolerance, and
//! `hit gate` for H or `no judge` where no bound entry stands), the reasons, the requalification,
//! the frozen Step 8 rules and the SHA-256 of the receipt bytes from that single read.
//!
//! `ticket` exits 0 for `PASS` and 1 for any other verdict. It exits 2 for a refused campaign, a
//! receipt it does not derive, a receipt without a bound verdict or without a measured candidate
//! and baseline revision, a head that is no 40-hex commit or not the unpatched candidate the
//! campaign measured, and a line holding a code point that the Unicode 13.0 data marks
//! nonprintable, which could add a line to the block.

mod binding;
mod bound;
mod calibration;
mod campaign;
mod cell;
mod check;
pub(crate) mod child;
mod columns;
mod command;
mod comparison;
mod controls;
#[cfg(test)]
pub(crate) mod edits_support;
mod floors;
mod frame;
#[cfg(test)]
pub(crate) mod frame_support;
mod gates;
mod level;
mod lister;
mod log;
mod manifest;
mod measure;
#[cfg(test)]
pub(crate) mod measure_support;
mod moments;
mod numbers;
#[cfg(test)]
pub(crate) mod numbers_support;
mod patterns;
mod policy;
mod power;
#[cfg(test)]
pub(crate) mod power_support;
mod records;
#[cfg(test)]
pub(crate) mod records_support;
#[cfg(test)]
pub(crate) mod replay;
mod report;
#[cfg(test)]
pub(crate) mod report_support;
mod repository;
mod samples;
#[cfg(test)]
pub(crate) mod samples_support;
mod sources;
#[cfg(test)]
pub(crate) mod sources_support;
mod spelled;
mod statistics;
#[cfg(test)]
pub(crate) mod test_support;
mod ticket;
#[cfg(test)]
pub(crate) mod tracked_tree;
mod values;
mod verdict;
mod vocabulary;

pub use crate::hit_gate::{Kind, Refusal};
pub use binding::{demote, hit_gate};
pub use bound::{
    Control, Sets, Stratum, aa_control, bound_entries, decide, inputs, member_bound, member_keys,
    outcome_keys, timed,
};
pub use calibration::{RESERVATION, calibrate};
pub use campaign::{admit_hosts, campaign_id, check_shape, is_revision, registration};
pub use cell::{Summarized, judge_cell, platform_problem};
pub use check::check;
pub use columns::{columns, frame_gaps, hardware_gaps, identity_values};
pub(crate) use command::unresolved;
pub use command::{checkout_sources, run};
pub use comparison::check_comparison;
pub use floors::floor_kind;
pub use frame::{TERM_KEYS, check_frame, check_term};
pub use gates::parent_gates;
pub use level::{level, wilson};
pub use lister::{Declaration, rust_declarations};
pub use log::check_log;
pub use manifest::{Roots, manifest_roots};
pub use measure::{Derived, measure};
pub use moments::{median, stdev};
pub use numbers::{
    Contrast, Observation, Ranks, block_contrast, finite, observation, order_bound, order_rank,
    ranks, term_drift, tolerance_of,
};
pub use patterns::{BytesPattern, COMMIT, DECLARATION, OWNER, PATHED, Pattern, SNAKE, VARIANT};
pub use policy::{check_policy, outcome};
pub use power::{FloorPowers, exceedance, floor_powers, pilot_floor, sign_power};
pub(crate) use records::spelled_path;
pub use records::{
    Record, RecordKind, Records, canonical, evidence_problem, fixed, load, pin, repository_path,
    retired,
};
pub use report::{Judges, report};
pub use repository::{
    Sources, Tracked, git_show, held_show, own_commit, prior_log, test_code, tracked,
};
pub use samples::{parse_samples, per_request, summarize};
pub use sources::{Anchor, classed, resolve, source_problem};
pub use spelled::below;
pub use statistics::check_statistics;
pub use ticket::{bound_text, ticket};
pub use values::{
    VALUES, ValueTest, Values, digest, fraction, is_pin, is_ref, malformed, text, texts,
};
pub use verdict::{DECLARED, authority_gaps, bound_verdict, cited, improvement, reader_verdicts};
pub use vocabulary::{
    ARRIVAL_KEYS, CAMPAIGN_KEYS, CLASSES, COLD, COLUMNS, COMPARISON_KEYS, CONTRASTS, CONTROLS,
    DERIVED, ENVELOPE, ENVELOPE_KEYS, EVIDENCE, F, FAMILY, FIELD_KEYS, FIXED, FLOOR_EXAMPLE,
    FLOORS, FRAME_KEYS, GATE_PROVENANCE, H, HANDOFF, HEADER, IDENTITY, KEYWORD, KINDS, LABELS,
    MAX_CELLS, MAX_HOSTS, MEASURED, NO_PATCH, ORDERS, PASS, POLICY_KEYS, PROPERTIES, PROSE,
    PROVISIONAL, R6, READERS, READINESS, RECORDS_PATH, REGRESSION, RETAINED, RETIRED, RULES, SETS,
    SIZING, SOURCES, STAGES, STATISTICS_KEYS, TAIL, TIMING, UNDECIDED, UNITS, VERDICT_NAMES,
    VERDICTS, WARM, WARM_ONLY,
};
