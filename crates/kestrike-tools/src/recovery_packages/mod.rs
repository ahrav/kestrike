//! The measurements and verdicts of one repeat of a recovery package, computed from the lines the repeat
//! prints; [`check`] holds a manifest's `packages` object to its rules, [`gaps`] lists one package's
//! open items, and [`credit`] decides a package's credit; [`judge`] returns the package receipt for a
//! campaign of repeats.
//!
//! A rule returns a value or a [`Refusal`] in the hit gate's form, whose [`Kind`] says who words its
//! sentence. Every input arrives as an argument, or as a file an argument names where [`admit`] reads a
//! repeat's receipt and raw artifacts, and every rule's outcome leaves as the return value. [`run`] reads the
//! manifest and the campaign that its arguments name, writes its outcome to standard output, to
//! standard error or to the file that `--output` names, and returns its exit code.
//!
//! # The packages
//!
//! The library judges the controller-reset recovery package (CR-1) and the process-kill control of the
//! reboot package (PK-1) from the hardware lane's receipts. The packages are the `packages` object of
//! `scripts/hardware-profiles.json`, so every lane receipt's `manifest_sha256` binds the package
//! definitions it ran under. [`run`] reads the manifest through
//! [`hit_gate::read_document`](crate::hit_gate::read_document), which holds the whole manifest to
//! [`hardware_lane::check_manifest`](crate::hardware_lane::check_manifest), and [`check`] then holds
//! the `packages` object to its members:
//!
//! - `interface`: the role, readiness, restoration, repeat and stop contract each package run follows:
//!   `repeats`, the repeat count from 1 to [`MAX_REPEATS`] or null while the platform owner has not
//!   approved one; `run_identity`, the lane episode of each repeat, `{campaign}-{package}-r{repeat}`;
//!   `readiness`, `restoration`, the `stop` roster of conditions that end a campaign, `witness`, the
//!   observed line names every repeat prints ([`WITNESS`]), and `legs`, the qualified recovery path's
//!   authority and coverage words a repeat's retained line must name, or null while no qualified path
//!   runs in a package case.
//! - `credit`: the native class and credit interface, which [`check`] requires to be null.
//! - `owner`: the text naming the owners, which [`gaps`] writes into the open item of the credit
//!   interface.
//! - `packages`: per package its `class`, its warm `recovery` class, its `injection` kind, the lane
//!   `profile`, `role` and `case` it runs, its class-specific `persistence` statement, its uncredited
//!   simulated-device `proxy` test, its injection `authority`, null or `{approver, injection}` with the
//!   approver's name and the package's own injection, and `unrun`, the legs no case runs, by reason.
//! - `excluded`: the packages the library never judges, each with its owner.
//!
//! A package's injection fixes its class ([`Injection`]): `controller-disable` is `controller-reset`
//! and `sigkill` is `process-kill`. [`check`] requires these pairings and the recovery class
//! `same-host-restart`: a reset or a kill recovers warm on its own volume, and the cold replacement is
//! the actual-volume-loss control. [`check`] returns every open item: each unsupported platform row,
//! each row on which a package's profile is not `runs` (the lane credits no receipt there), each owner
//! input a package lacks ([`gaps`]), and each unrun leg, which stays outside its package's credit.
//!
//! # The campaign
//!
//! [`run`]'s `judge` reads the campaign file the campaign driver writes and hands its decoded object
//! to [`judge`](fn@judge), which takes the keys of [`CAMPAIGN_KEYS`]:
//!
//! - `campaign`: `package-` and the first 16 hexadecimal digits of SHA-256 over the manifest digest,
//!   the package and the revision, joined by `/` ([`campaign_id`]), so one manifest, package and
//!   revision have one campaign.
//! - `package`: a key of the `packages` object.
//! - `revision`: the 40-hex commit every receipt must name.
//! - `runs`: `[{repeat, receipt}]`, at most [`MAX_REPEATS`]: the repeat number from 1 and the path of
//!   its lane receipt. Each repeat's lane episode is its run identity. The case's output files, the
//!   `.stdout` and `.stderr` siblings the lane writes beside the receipt, are the run's raw artifacts.
//! - `stopped`: optional `{repeat, reason}`: the repeat at which the campaign stopped, its last run,
//!   and the roster condition that stopped it.
//! - `safety`: the hit gate's AWS safety manifest
//!   ([`hit_gate::safety_gaps`](crate::hit_gate::safety_gaps)), whose creates or standing resources
//!   cover every host instance and volume the admitted repeats bind, with teardown and no residue.
//!
//! The library opens each path as given, so a relative path resolves against the working directory.
//!
//! # Admission
//!
//! Each repeat runs as its own lane run under a fresh observer log,
//! `scripts/hardware-lane.py run --observer DIR --episode <run identity>`: the lane records a case's
//! start event and its `observe:` lines only there, and a sweep qualifies only when `KESTRIKE_EPISODE`
//! is the run identity and the host runs the package role alone. [`admit`](fn@admit) admits a repeat when the
//! lane's judgment, which [`run`] takes from
//! [`hardware_lane::judge_profile`](crate::hardware_lane::judge_profile), credits its receipt under
//! the current manifest digest and revision, its episode is its run identity, its case's start event
//! names the package's profile, role, case and run identity and holds the integer ordinal 1, the first
//! event of that episode's log, its mappings file kept one digest across the case, and it records a
//! host instance and a bound volume.
//!
//! A repeat's raw artifacts bind its lines: every witness the case declares appears in the raw output
//! as often as the receipt counts it, the raw stderr artifact holds exactly one complete `observe:`
//! line of each witness name and of its injection, each equal to the one line of that name the receipt
//! records, the raw stdout artifact holds none of them, each of those lines begins with every witness
//! the case declares for its name, the libtest summary the raw artifacts give is the receipt's, each
//! line matches its fixed shape with every number inside its source type and spelled as the case
//! prints it, the retained line names the run identity as its episode, and it measures both or neither
//! of its unaffected and affected bytes. [`parse`] refuses a repeated object key in a receipt and in
//! the campaign file. The campaign driver attests that each run identity ran once: a receipt records
//! the run of its own observer directory alone.
//!
//! A repeat that is not admitted is missing evidence: the repeat carries the first reason, the lane's
//! own for an uncredited receipt, every verdict of the repeat reads inconclusive, and the campaign must
//! record its stop at that repeat. A cycle that breaks a rule of its case is such a repeat: each
//! hardware case prints its retained, residual and persisted lines only after its own judge passed, so
//! the case fails, the lane leaves its receipt uncredited, and the repeat is missing with the lane's
//! reason, which names the case's exit and libtest summary; the case's panic line in the raw stderr
//! artifact names the rule. A `fail <rule>` verdict therefore marks an admitted repeat whose lines disagree with its
//! case's pass, with each other or with their order, or whose receipt carries another restoration than
//! the declared one.
//!
//! # Verdicts
//!
//! An admitted repeat takes five independent verdicts ([`verdicts`], in the order of [`KINDS`]), each
//! `pass`, `fail <rule>` or `inconclusive`, the last when a rule's evidence is unmeasured and no rule
//! failed:
//!
//! - safety: no wrong read (`ExactBytes`), the covered object missed (`CoveredObjectMisses`) and no
//!   fill reservation overlapped a served object (`DisjointAllocation`).
//! - containment: the exact injection observable: CC.EN and CSTS.RDY read zero after the controller
//!   disable, or the child died by signal 9 (`InjectionObserved`); the `persisted` line names the
//!   checkpoint the injection line names and follows the injection line in the raw stderr artifact
//!   (`PersistenceWitnessed`), where one process prints both lines; the receipt carries the declared
//!   restoration (`RestorationDeclared`); and `RestorationObserved`, unmeasured for every repeat, which
//!   stands for a repeat's restoration outcome and PK-1's containment of the killed child's DMA, so
//!   containment reads `inconclusive` where no other containment rule fails.
//! - retention: S holds a member and every member of S served (`RetainedSetServed`); the retained
//!   line's checkpoint session is the persisted checkpoint's, the retained line's recovered session
//!   exceeds that checkpoint session, and the retained line follows the injection line in the raw
//!   stderr artifact (`RecoveredFromTheCheckpoint`); the bytes of the members served equal the
//!   unaffected bytes and the unaffected and affected bytes sum to the eligible bytes, unmeasured when
//!   the retained line reports a damaged unit (`UnaffectedBytesServed`); and the load's counts agree on
//!   the retained and persisted lines, the checkpoint captured S and the covered entry, the load covers
//!   every captured entry, and it installed S plus the covered entry exactly when that entry served
//!   (`LoadCounts`). The case's own judge holds the covered entry to an omission; a served covered
//!   object fails `CoveredObjectMisses` of safety alone, and a member of S that misses fails
//!   `RetainedSetServed`.
//! - progress: a first warm hit, measured in microseconds from the recovered tenure's attach to its
//!   first exact read (`FirstWarmHit`), and at least one fill reservation at Live (`FillAtLive`), which
//!   the case's own judge counts under `DisjointAllocation`.
//! - residuals: every signed residual reads `+0` (`ResidualsZero`), the retired slots counted against
//!   the fill reservations the cycle dropped, and the residual line follows the injection line in the
//!   raw stderr artifact (`ResidualsAfterTheInjection`), since the inventory is the recovered tenure's;
//!   the retired bytes and the pool-wide waste that the residual line also prints stand in the receipt
//!   as recorded values alone.
//!
//! The package's verdict per kind is the worst over its repeats ([`worst`]): a failed rule, then
//! inconclusive. A campaign reason is a wrong campaign id, repeats out of order, a stop, a stop reason
//! off the roster, a run past the stop, a repeat count other than the declared one, a missing repeat
//! without its stop, a receipt or raw stderr artifact two repeats share (honest repeats can print the
//! same stdout, so the judgment compares the stderr artifacts that carry the witness lines), admitted
//! repeats on different platform rows, toolchains, dependency sets or build environments, a retained
//! line naming other legs than the declared ones, or a safety gap.
//!
//! [`credit`] needs every kind `pass`, no campaign reason and no open item of the package's own
//! ([`gaps`]); a supported row is the lane's condition for each admitted repeat. `RestorationObserved`
//! reads unmeasured and [`gaps`] lists the native class and credit interface for every package, so
//! every package stays uncredited. A package short of credit reads `fail` when a kind failed and
//! `inconclusive` otherwise; the receipt's `unrun` lists the package's unrun legs beside its verdict.
//!
//! # The receipt
//!
//! The receipt holds the envelope ([`ENVELOPE`]), `manifest_sha256`, `campaign_sha256`, `judge_sha256`
//! (the judge's build-time digest, [`judges::digest`](crate::judges::digest) of `recovery_packages`,
//! recorded for provenance alone), the campaign, package, class, recovery class, persistence
//! statement, injection authority, revision, open items, excluded packages, unrun legs, the admitted
//! repeats' shared identity, each repeat's number and run identity with, for an admitted repeat, its
//! receipt and raw artifact digests, measurements (S, its served, eligible, unaffected and affected
//! bytes, the first warm hit, the authority and coverage legs the retained line names, the signed
//! residuals, the retirement counts, the persisted checkpoint and the injection) and verdicts, and for
//! a missing repeat its `missing` reason, the package verdicts, the reasons, `credited` and the
//! verdict.
//!
//! [`run`]'s `judge` exits 0 only for a credited package, 1 for any other verdict, and 2 with no
//! receipt for refused input: a malformed manifest, packages object or campaign file, or a failed
//! receipt write. The tool `recovery-packages` ignores SIGXFSZ ahead of [`run`], so a write to a
//! standard stream past the soft file size limit returns `EFBIG` and the command exits 120.
//!
//! # Reading
//!
//! [`parse`] reads the campaign and each lane receipt as UTF-8 behind one dropped byte order mark; a
//! float token there stands as the double nearest the value it spells, whatever the count of its
//! digits and of its exponent's significant digits.

mod admit;
#[cfg(test)]
pub(crate) mod campaign_support;
mod command;
#[cfg(test)]
pub(crate) mod filled;
mod judge;
mod measure;
mod packages;
#[cfg(test)]
pub(crate) mod repeat_support;
mod shapes;
#[cfg(test)]
pub(crate) mod test_support;

pub use crate::hit_gate::{Kind, Refusal};
pub use admit::{Repeat, admit, complete_lines, lines, parse};
pub use command::run;
pub use judge::{CAMPAIGN_KEYS, ENVELOPE, campaign_id, judge, worst};
pub use measure::{Line, Lines, Measurements, measure, verdicts};
pub use packages::{KINDS, MAX_REPEATS, check, credit, gaps};
pub use shapes::{Injection, WITNESS};
